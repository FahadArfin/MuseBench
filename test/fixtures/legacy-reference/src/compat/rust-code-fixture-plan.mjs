import {sqliteFilePath} from '../shared/sqlite-path.mjs';
// Shared Electron/native fixture workload. This module never constructs a provider runtime.
import {readFile,stat,lstat,mkdir,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {validateFixtureProfile,validateFixtureSqliteFiles} from './rust-host.mjs';
import {CODE_SOURCE_POLICY,CODE_SOURCE_POLICY_SHA256,createCodeSourceSchedule} from './continuation-code-source-policy.mjs';
const PLAN='code-history-streams-v1',RECEIPT='.musebench-code-fixture-plan.json';
export const CODE_FIXTURE_HASHES=Object.freeze({messages:'29cd0b7a10338b3fc636540b9eebc39bcfa015c2dd25bb1ffa6789ed97a64bd6',streams:'77689f04f929c002d889638fe190334ddf91a5681066e10c1355505021a76c6b'});
export const CODE_FIXTURE_TASKS=Object.freeze({history:'fixture-history',streams:Object.freeze(Array.from({length:4},(_,i)=>'fixture-stream-'+i))});
const digest=value=>createHash('sha256').update(value).digest('hex');
async function noLinks(file){let current=path.parse(file).root;for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){current=path.join(current,part);try{if((await lstat(current)).isSymbolicLink())throw Error('Fixture plan links are forbidden.');}catch(e){if(e.code!=='ENOENT')throw e;}}}
async function boundedJson(file,max){await noLinks(file);if((await stat(file)).size>max)throw Error('Fixture corpus byte bound exceeded.');const bytes=await readFile(file);return{bytes,value:JSON.parse(bytes)};}
const absent=async file=>{try{await lstat(file);return false;}catch(e){if(e.code==='ENOENT')return true;throw e;}};
export async function loadCodeFixturePlan({fixtureRoot,dataDir,fixturePlan,sourcePolicyId}){
 if(fixturePlan!==PLAN)throw Error('Unknown fixture plan.');
 if(sourcePolicyId!==undefined&&sourcePolicyId!==CODE_SOURCE_POLICY.id)throw Error('Unknown source policy.');
 const sourcePolicy=sourcePolicyId===undefined?null:CODE_SOURCE_POLICY;
 ({fixtureRoot,dataDir}=await validateFixtureProfile({fixtureRoot,dataDir}));
 let owner;try{({value:owner}=await boundedJson(path.join(dataDir,'.rust-host-owner.json'),4096));}catch{throw Error('Fixture plan requires a held host owner lease.');}
 if(owner.schemaVersion!==1||owner.pid!==process.pid||owner.dataDir!==dataDir||typeof owner.capability!=='string'||owner.capability.length<16)throw Error('Fixture plan host owner lease mismatch.');
 const verifyOwner=async()=>{const {value:current}=await boundedJson(path.join(dataDir,'.rust-host-owner.json'),4096);if(JSON.stringify(current)!==JSON.stringify(owner))throw Error('Fixture plan host owner lease changed.');};
 const {value:manifest}=await boundedJson(path.join(fixtureRoot,'manifest.json'),65536);
 if(manifest.schemaVersion!==1||manifest.seed!==20261105||manifest.root!==fixtureRoot||manifest.paths?.messages!=='corpus/messages.json'||manifest.paths?.streams!=='corpus/streams.json')throw Error('Invalid frozen fixture manifest.');
 const messagesFile=await boundedJson(path.join(fixtureRoot,'corpus','messages.json'),32*1024*1024),streamsFile=await boundedJson(path.join(fixtureRoot,'corpus','streams.json'),4*1024*1024);
 if(manifest.corpusHashes?.messages!==CODE_FIXTURE_HASHES.messages||manifest.corpusHashes?.streams!==CODE_FIXTURE_HASHES.streams||digest(messagesFile.bytes)!==CODE_FIXTURE_HASHES.messages||digest(streamsFile.bytes)!==CODE_FIXTURE_HASHES.streams)throw Error('Frozen fixture corpus hash mismatch.');
 const messages=messagesFile.value,streams=streamsFile.value;
 if(!Array.isArray(messages)||messages.length!==10000||messages.some((m,i)=>m.id!=='message-'+String(i).padStart(5,'0')||!['assistant','user'].includes(m.role)||typeof m.at!=='string'||m.at.length>100||typeof m.text!=='string'||m.text.length>65536))throw Error('Invalid bounded history corpus.');
 if(!Array.isArray(streams)||streams.length!==4||streams.some((s,i)=>s.id!=='chat-'+i||!Array.isArray(s.events)||s.events.length!==1200||s.events.some((e,n)=>e.atMs!==n*100+i*17||typeof e.text!=='string'||e.text.length>2048)))throw Error('Invalid bounded stream corpus.');
 const sourceStreams=sourcePolicy?createCodeSourceSchedule(streams):null;
 const identity={schemaVersion:1,fixturePlan:PLAN,messagesSha256:manifest.corpusHashes.messages,streamsSha256:manifest.corpusHashes.streams,...(sourcePolicy?{sourcePolicy:{id:sourcePolicy.id,sha256:CODE_SOURCE_POLICY_SHA256,measurementContractId:sourcePolicy.measurementContractId}}:{})};
 let controller,closed=false,closing=null,timer=null,workload='loaded-history',elapsed=0,startAt=0,callbacks=0,controllerStreamTasks=0,initialized=false,selecting=Promise.resolve(),armedTask=null;
 let idlePrepared=null,idleFailure=null;
 let sourceState='unarmed',sourceFailure=null;const sourceChunks=[0,0,0,0];
 const runtimes=new Map(),clocks=new Set();
 const stopClock=handle=>{clearInterval(handle);clocks.delete(handle);if(timer===handle)timer=null;};
 const stopClocks=()=>{for(const handle of clocks)stopClock(handle);timer=null;};
 const requireOpen=()=>{if(closed)throw Error('Fixture plan closed.');};
 const blocked=()=>{throw Error('Only the explicit synthetic fixture schedule is allowed.');};
 function runtimeFactory(){
  let taskId=null,started=false;const listeners=new Set();let snapshot={status:'unavailable',transport:'exec',permissionVerified:false,cleanup:'confirmed',messages:[],runId:null,reason:'Synthetic fixture only'};
  const emit=patch=>{snapshot={...snapshot,...patch};for(const fn of listeners){callbacks++;fn(snapshot);}};
  const runtime={snapshot:()=>structuredClone(snapshot),statusSnapshot:()=>({status:snapshot.status,cleanup:snapshot.cleanup}),subscribe(fn){listeners.add(fn);return()=>listeners.delete(fn);},async connect(request){if(armedTask!==request.browserTaskId||!CODE_FIXTURE_TASKS.streams.includes(request.browserTaskId))blocked();taskId=request.browserTaskId;runtimes.set(taskId,runtime);emit({status:'idle',cleanup:'confirmed'});},async send(){if(armedTask!==taskId||started)blocked();started=true;controllerStreamTasks++;emit({status:'running',runId:null,cleanup:'confirmed',inputAccepted:false,messages:[]});emit({runId:'fixture-run-'+taskId,inputAccepted:true});},async disconnect(){emit({status:'unavailable',cleanup:'confirmed',permissionVerified:false});},advance(ms){if(!started||snapshot.status!=='running')return;const i=CODE_FIXTURE_TASKS.streams.indexOf(taskId),schedule=(sourceStreams??streams)[i],events=schedule.events.filter(e=>e.atMs<=ms);const text=`Synthetic stream ${i}\n`+events.map(e=>e.text).join('');if(sourcePolicy)sourceChunks[i]=events.length;emit({messages:[{id:'stream-chat-'+i,kind:'agentMessage',text}]});},decide:blocked,answerInput:blocked,steer:blocked,forkSession:blocked,compact:blocked};return runtime;
 }
 const act=async action=>{requireOpen();const state=await controller.dispatch(action);requireOpen();if(state.error)throw Error('Fixture controller operation failed: '+state.error);return state;};
 async function seed(createController,options){
  await verifyOwner();
  const receipt=path.join(dataDir,RECEIPT),database=path.join(dataDir,'musebench.sqlite');await noLinks(receipt);
  if(!await absent(receipt)){const {value:prior}=await boundedJson(receipt,4096);if(JSON.stringify(prior)!==JSON.stringify(identity))throw Error('Existing fixture plan identity mismatch.');return;}
  if(!await absent(database))throw Error('Refusing to overwrite an existing unseeded fixture profile.');
  const roots=[path.join(fixtureRoot,'project'),...Array.from({length:4},(_,i)=>path.join(fixtureRoot,'stream-projects','chat-'+i))];
  for(const root of roots){await noLinks(root);await mkdir(root,{recursive:true});const file=path.join(root,'README.fixture.txt');await noLinks(file);if(await absent(file))await writeFile(file,'Owned synthetic controller fixture.\n',{flag:'wx'});}
  await validateFixtureSqliteFiles(dataDir);
  controller=await createController({...options,runtime:undefined,runtimeFactory});const captured=[];
  try{for(const [i,root]of roots.entries()){await act({type:'openProject',path:root});const state=await act({type:'newTask',request:i?'Synthetic stream '+(i-1):'Synthetic fixture history',mode:i?'muse':'manual'});captured.push({task:state.task,project:state.activeProject});}}finally{await controller.close();controller=null;}
  await verifyOwner();await validateFixtureSqliteFiles(dataDir);const {DatabaseSync}=await import('node:sqlite'),{createHistoryStore}=await import('../controller/chat-history.mjs');const db=new DatabaseSync(sqliteFilePath(database));
  try{
   const saved=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json),tasks=[],projects=[],baselines=[];
   for(const [i,item]of captured.entries()){
    const id=i?CODE_FIXTURE_TASKS.streams[i-1]:CODE_FIXTURE_TASKS.history,projectId=i?'fixture-project-stream-'+(i-1):'fixture-project-history',at='2026-11-05T00:00:00.000Z';
    const task={...item.task,id,projectId,createdAt:at,updatedAt:at,messages:i?[]:messages.slice(-150)};tasks.push(task);projects.push({...item.project,id:projectId,name:i?'Synthetic stream '+(i-1):'Synthetic history'});
    baselines.push({...db.prepare('SELECT revision,json FROM baselines WHERE task_id=?').get(item.task.id),taskId:id});
   }
   db.exec('BEGIN IMMEDIATE');for(const table of ['tasks','projects','baselines','chat_history','history_coverage','history_terms','history_images'])db.exec('DELETE FROM '+table);
   const history=createHistoryStore(db);for(const [i,task]of tasks.entries()){db.prepare('INSERT INTO tasks(id,json) VALUES(?,?)').run(task.id,JSON.stringify(task));db.prepare('INSERT INTO projects(id,json) VALUES(?,?)').run(projects[i].id,JSON.stringify(projects[i]));const baseline=baselines[i];db.prepare('INSERT INTO baselines(task_id,revision,json) VALUES(?,?,?)').run(task.id,baseline.revision,baseline.json);}
   history.sync({...tasks[0],messages});saved.projects=projects;saved.activeProject=projects[0];saved.task=tasks[0];saved.tasks=[];saved.drafts={};db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(saved));
   if(db.prepare('SELECT count(*) n FROM chat_history WHERE task_id=?').get(CODE_FIXTURE_TASKS.history).n!==10000)throw Error('Fixture canonical history count mismatch.');db.exec('COMMIT; PRAGMA wal_checkpoint(TRUNCATE)');
  }catch(error){try{db.exec('ROLLBACK');}catch{}throw error;}finally{db.close();}
  await writeFile(receipt,JSON.stringify(identity),{flag:'wx'});
 }
 async function openController({createController,options}){if(controller||closed)throw Error('Fixture plan already opened or closed.');await seed(createController,options);await verifyOwner();await validateFixtureSqliteFiles(dataDir);controller=await createController({...options,runtime:undefined,runtimeFactory});return controller;}
 async function advance(ms){if(idlePrepared)throw Error('Idle source forbids advancing streams.');if(closed)throw Error('Fixture plan closed.');if(sourcePolicy)throw Error('Source policy reserves private clock control.');if(!Number.isFinite(ms)||ms<elapsed||ms>120000)throw Error('Fixture clock must advance monotonically within 120 seconds.');elapsed=ms;for(const runtime of runtimes.values())runtime.advance(ms);}
 const requireSource=()=>{requireOpen();if(!sourcePolicy)throw Error('Explicit source policy required.');};
 const failSource=reason=>{sourceFailure??=reason;if(!closed)sourceState='failed';};
 const sourceSnapshot=()=>({scope:'source-recipe-only',policyId:sourcePolicy.id,policySha256:CODE_SOURCE_POLICY_SHA256,measurementContractId:sourcePolicy.measurementContractId,status:sourceState,failure:sourceFailure,emittedChunks:[...sourceChunks],combinedStreamsSha256:sourcePolicy.recipe.combinedStreamsSha256,runtimeAcceptance:false,continuousActivityVerified:false,presentationVerified:false});
 async function armSourcePhase(){
  if(idlePrepared)throw Error('Idle source forbids arming streams.');
  requireSource();if(!controller)throw Error('Source controller must be opened before arming.');if(sourceState!=='unarmed')throw Error('Source phase can arm only once; current state '+sourceState+'.');
  sourceState='arming';
  selecting=selecting.catch(()=>{}).then(async()=>{
   try{
    requireOpen();await verifyOwner();requireOpen();stopClocks();
    for(const taskId of CODE_FIXTURE_TASKS.streams)if(controller.readChatHistory({taskId,limit:1}).total!==0)throw Error('Existing source payload or arm history prevents rearming.');
    for(const taskId of CODE_FIXTURE_TASKS.streams){
     await verifyOwner();await act({type:'selectTask',id:taskId});await verifyOwner();requireOpen();armedTask=taskId;
     try{await act({type:'sendMessage',text:'Synthetic stream fixture; no provider execution.'});}finally{armedTask=null;}
    }
    await verifyOwner();await act({type:'selectTask',id:CODE_FIXTURE_TASKS.history});await verifyOwner();requireOpen();
    initialized=true;workload='streaming';sourceState='armed';return{...sourceSnapshot(),taskIds:CODE_FIXTURE_TASKS,controllerStreamTasks,observation:benchmarkObservation()};
   }catch(error){failSource('Source arming failed; partial runtime state retained.');throw error;}
  });return selecting;
 }
 async function advanceSourcePhase(ms){
  requireSource();if(!['armed','running'].includes(sourceState))throw Error('Source phase is not armed; current state '+sourceState+'.');
  selecting=selecting.catch(()=>{}).then(async()=>{
   requireSource();if(!['armed','running'].includes(sourceState))throw Error('Source phase state '+sourceState+' cannot advance.');
   if(!Number.isFinite(ms)||ms<elapsed||ms>124000)throw Error('Source clock must advance monotonically within 124000ms.');
   try{await verifyOwner();requireOpen();elapsed=ms;for(const runtime of runtimes.values())runtime.advance(ms);sourceState='running';return sourceSnapshot();}
   catch(error){failSource('Source advance failed; partial payload state retained.');throw error;}
  });return selecting;
 }
 async function select(next,{automatic=true}={}){
  if(idlePrepared)throw Error('Idle source selection is retained.');
  requireOpen();if(!['idle-code','loaded-history','streaming'].includes(next))throw Error('Unsupported fixture workload.');
  if(sourcePolicy&&(next==='streaming'||sourceState!=='unarmed'))throw Error('Source policy reserves fixture selection; use normal controller task selection.');
  selecting=selecting.catch(()=>{}).then(async()=>{requireOpen();stopClocks();workload=next;if(next==='streaming'){
   if(!initialized){for(const taskId of CODE_FIXTURE_TASKS.streams){await act({type:'selectTask',id:taskId});armedTask=taskId;try{await act({type:'sendMessage',text:'Synthetic stream fixture; no provider execution.'});}finally{armedTask=null;}}initialized=true;}
   await act({type:'selectTask',id:CODE_FIXTURE_TASKS.streams[0]});await advance(elapsed);requireOpen();startAt=performance.now()-elapsed;if(automatic){const owned=setInterval(()=>{if(closed||timer!==owned||workload!=='streaming'){stopClock(owned);return;}void advance(Math.min(120000,performance.now()-startAt)).catch(()=>stopClock(owned));},100);timer=owned;clocks.add(owned);owned.unref();}
  }else await act({type:'selectTask',id:CODE_FIXTURE_TASKS.history});return{workload,taskId:controller.getState().task?.id,taskIds:CODE_FIXTURE_TASKS};});return selecting;
 }
 async function readLoadedHistory(limit=600){
  if(closed)throw Error('Fixture plan closed.');if(!Number.isInteger(limit)||limit<1||limit>600)throw Error('Loaded history bound is 600.');let before,selected=[],historyPageReads=0,historyBodyReads=0;
  while(selected.length<limit){const page=controller.readChatHistory({taskId:CODE_FIXTURE_TASKS.history,...(before?{before}:{}),limit:Math.min(50,limit-selected.length)});historyPageReads++;selected.unshift(...page.messages);if(!page.before||!page.messages.length)break;before=page.before;}
  const loaded=selected.map(item=>{let text='',offset=0,record;do{const page=controller.readChatHistory({taskId:CODE_FIXTURE_TASKS.history,messageId:item.id,offset,limit:1});historyBodyReads++;record=page.messages[0];if(!record||!record.text.length&&offset<record.textLength)throw Error('Fixture canonical body read incomplete.');text+=record.text;offset+=record.text.length;}while(offset<record.textLength);return{id:record.id,role:record.role,at:record.at,text};});
  const ids=loaded.map(m=>m.id);return{messages:loaded,receipt:{source:'actual-controller-history',historyPageReads,historyBodyReads,bodySha256:digest(JSON.stringify(loaded)),loadedIds:ids,loadedIdsSha256:digest(JSON.stringify(ids)),loadedContentSha256:digest(JSON.stringify(loaded.map(m=>[m.id,m.role,m.at,m.text])))}};
 }

 const sameRevision=(a,b)=>a?.status==='current'&&b?.status==='current'&&['storeGeneration','taskId','taskRevision','databaseEpoch'].every(key=>a[key]===b[key]);
 function idleState(){
  requireOpen();if(idleFailure)throw Error(idleFailure);
  const state=controller.getState(),selection=controller.readCodeSelection();
  if(state.error||state.busy||state.task?.id!==CODE_FIXTURE_TASKS.history||state.activeProject?.id!=='fixture-project-history'||selection.target?.taskId!==CODE_FIXTURE_TASKS.history||selection.target?.projectId!=='fixture-project-history')throw Error('Idle selected history owner changed or is unavailable.');
  const activeRuntimeCount=(state.tasks??[]).filter(task=>task.runtimeBusy===true).length;
  if(activeRuntimeCount||state.runtime?.pending||['running','connecting','blocked','uncertain'].includes(state.runtime?.status)||controllerStreamTasks!==0||runtimes.size!==0||clocks.size!==0||timer!==null||initialized||sourceState!=='unarmed')throw Error('Idle source has active runtime or stream state.');
  for(const taskId of CODE_FIXTURE_TASKS.streams)if(controller.readChatHistory({taskId,limit:1}).total!==0)throw Error('Idle source contains stream history.');
  const historyRevision=controller.readChatHistoryRevision(CODE_FIXTURE_TASKS.history);
  if(historyRevision.status!=='current')throw Error('Idle history revision is unavailable.');
  const retainedCount=controller.readChatHistory({taskId:CODE_FIXTURE_TASKS.history,limit:1}).total;
  if(retainedCount!==10000)throw Error('Idle retained history count changed.');
  return{selection,historyRevision,activeRuntimeCount,retainedCount,callbacks};
 }
 function observeIdleHistory(){
  if(!idlePrepared)throw Error('Idle source was not prepared.');
  try{
   const state=idleState();
   if(!sameRevision(state.historyRevision,idlePrepared.historyRevision)||state.selection.selection!==idlePrepared.selection.selection||state.callbacks!==idlePrepared.runtimeCallbacks)throw Error('Idle source history, selection or runtime callbacks changed.');
   return structuredClone(idlePrepared);
  }catch(error){idleFailure??=error.message;throw error;}
 }
 async function prepareIdleHistory(){
  requireOpen();if(idlePrepared)throw Error('Idle history can prepare only once.');
  selecting=selecting.catch(()=>{}).then(async()=>{
   requireOpen();if(idlePrepared)throw Error('Idle history can prepare only once.');await verifyOwner();requireOpen();
   if(sourcePolicy)throw Error('Idle preparation forbids the active source policy.');
   const before=idleState(),ordered=[];let cursor,historyPageReads=0,historyBodyReads=0;
   do{
    const observed=controller.readChatHistoryVersioned({taskId:CODE_FIXTURE_TASKS.history,...(cursor?{before:cursor}:{}),limit:50});
    if(!sameRevision(observed.historyRevision,before.historyRevision)||observed.page.total!==10000||observed.page.coverage!=='app-received')throw Error('Idle qualified history changed during preparation.');
    const page=observed.page;historyPageReads++;
    if(!page.messages.length||page.messages.length>50)throw Error('Idle history page stalled.');
    ordered.unshift(...page.messages);cursor=page.before;
    if(ordered.length>10000)throw Error('Idle history exceeds the frozen corpus.');
   }while(cursor);
   if(ordered.length!==10000)throw Error('Idle history is incomplete.');
   const actual=ordered.map((item,index)=>{
    const expected=messages[index];
    if(item.id!==expected.id||item.role!==expected.role||item.at!==expected.at)throw Error('Idle history ordinal identity differs from the sealed corpus.');
    let text='',offset=0;
    do{
     const observed=controller.readChatHistoryVersioned({taskId:CODE_FIXTURE_TASKS.history,messageId:item.id,offset,limit:1});
     const row=observed.page.messages[0];historyBodyReads++;
     if(!sameRevision(observed.historyRevision,before.historyRevision)||!row||row.id!==expected.id||row.role!==expected.role||row.at!==expected.at||row.offset!==offset||row.textLength!==expected.text.length||typeof row.text!=='string'||!row.text.length&&offset<row.textLength)throw Error('Idle body identity or history revision changed.');
     text+=row.text;offset+=row.text.length;
     if(offset>expected.text.length)throw Error('Idle body exceeded the sealed corpus.');
    }while(offset<expected.text.length);
    if(text!==expected.text)throw Error('Idle history text differs from the sealed corpus.');
    return{id:item.id,role:item.role,at:item.at,text};
   });
   await verifyOwner();requireOpen();const after=idleState();
   if(!sameRevision(before.historyRevision,after.historyRevision)||before.selection.selection!==after.selection.selection||before.callbacks!==after.callbacks)throw Error('Idle source changed during preparation.');
   const loaded=actual.slice(-600),loadedIds=loaded.map(row=>row.id),tuples=rows=>rows.map(row=>[row.id,row.role,row.at,row.text]);
   idlePrepared={target:{projectId:'fixture-project-history',taskId:CODE_FIXTURE_TASKS.history},selection:after.selection,historyRevision:after.historyRevision,retainedCount:actual.length,ordinalScope:'sealed-corpus-zero-based',firstOrdinal:0,lastOrdinal:actual.length-1,corpusSha256:identity.messagesSha256,retainedContentSha256:digest(JSON.stringify(tuples(actual))),loadedIds,loadedIdsSha256:digest(JSON.stringify(loadedIds)),loadedContentSha256:digest(JSON.stringify(tuples(loaded))),activeRuntimeCount:after.activeRuntimeCount,controllerStreamTasks,runtimeCallbacks:after.callbacks,historyPageReads,historyBodyReads};
   return observeIdleHistory();
  });
  return selecting;
 }
 async function selectStream(index){if(closed||!initialized||workload!=='streaming'||!Number.isInteger(index)||index<0||index>3)throw Error('Fixed stream selection is unavailable.');return{taskId:(await act({type:'selectTask',id:CODE_FIXTURE_TASKS.streams[index]})).task.id};}
 function benchmarkObservation(){
  const selectedTaskId=controller?.readCodeSelection().target?.taskId??null;
  const observed=[];
  if(initialized&&!closed)for(const [i,taskId] of CODE_FIXTURE_TASKS.streams.entries()){
   const bodyId='runtime:stream-chat-'+i;
   let text='',offset=0,record;
   do {
    record=controller.readChatHistory({taskId,messageId:bodyId,offset,limit:1}).messages[0];
    if(!record)break;
    text+=record.text;
    offset+=record.text.length;
   } while(record.text.length&&offset<record.textLength);
   if(record)observed.push({
    taskId,bodyId,
    recordRevision:digest(JSON.stringify({body:text,role:record.role,at:record.at,turnId:record.turnId,captureTruncated:record.captureTruncated})),
    textSha256:digest(text),utf8Bytes:Buffer.byteLength(text),
   });
  }
  return {selectedTaskId,streams:observed};
 }
 function close(){if(closing)return closing;closed=true;stopClocks();if(sourcePolicy)sourceState='closing';closing=(async()=>{try{await selecting.catch(()=>{});stopClocks();await controller?.close();if(sourcePolicy)sourceState='closed';}catch(error){if(sourcePolicy){sourceFailure??='Source close remains unknown.';sourceState='close-unknown';}throw error;}})();return closing;}
 return{openController,select,selectStream,advance,prepareIdleHistory,observeIdleHistory,armSourcePhase,advanceSourcePhase,readLoadedHistory,benchmarkObservation,close,taskIds:CODE_FIXTURE_TASKS,diagnostics:()=>({fixturePlan:PLAN,workload,elapsedMs:elapsed,providerRequests:0,controllerStreamTasks,runtimeCallbacks:callbacks,corpusHashes:{messages:identity.messagesSha256,streams:identity.streamsSha256},...(sourcePolicy?{sourcePhase:sourceSnapshot()}:{})})};
}
