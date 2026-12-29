// Opt-in synthetic benchmark only. No installed profile discovery or provider execution.
import {lstat,realpath,readFile} from 'node:fs/promises';
import path from 'node:path';
import http from 'node:http';
import https from 'node:https';
import http2 from 'node:http2';
import {syncBuiltinESMExports} from 'node:module';
import {randomUUID,createHash} from 'node:crypto';
export const FIXTURE_MARKER='.musebench-rust-pilot-fixture.json';
export const fixtureMarker={schemaVersion:1,purpose:'MuseBench disposable Rust migration fixture',seed:20261105};
const inside=(root,file)=>{const relative=path.relative(root,file);return relative===''||!path.isAbsolute(relative)&&relative!=='..'&&!relative.startsWith('..'+path.sep);};
export async function noFixtureLinks(file){
 let current=path.parse(file).root;
 for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){
  current=path.join(current,part);
  try{if((await lstat(current)).isSymbolicLink())throw Error('Fixture path cannot contain a symbolic link or junction.');}catch(error){if(error.code!=='ENOENT')throw error;}
 }
}
export async function fixturePath(root,relative){
 if(typeof root!=='string'||!path.isAbsolute(root))throw Error('An absolute marked fixture root is required.');
 await noFixtureLinks(root);const canonical=await realpath(root);
 let marker;try{marker=JSON.parse(await readFile(path.join(canonical,FIXTURE_MARKER),'utf8'));}catch{throw Error('Missing marked fixture root.');}
 if(marker.schemaVersion!==1||marker.purpose!==fixtureMarker.purpose)throw Error('Invalid fixture marker.');
 if(typeof relative!=='string'||path.isAbsolute(relative))throw Error('Fixture path must be relative.');
 const result=path.resolve(canonical,relative);if(!inside(canonical,result))throw Error('Fixture path escapes outside its root.');
 await noFixtureLinks(result);return result;
}
export function denyFixtureNodeNetwork(){
 const deny=()=>{throw Error('Node provider network access is disabled in the synthetic migration fixture.');};
 const originalFetch=globalThis.fetch,saved=[];
 globalThis.fetch=async()=>deny();
 for(const [module,methods]of [[http,['request','get']],[https,['request','get']],[http2,['connect']]])for(const name of methods){saved.push([module,name,module[name]]);module[name]=deny;}
 syncBuiltinESMExports();
 return()=>{globalThis.fetch=originalFetch;for(const [module,name,original]of saved)module[name]=original;syncBuiltinESMExports();};
}
export function fixturePersonalOptions(fixture){return fixture?.personalFixture?{accountReader:null,sessionReady:()=>true,continuationFixture:{enabled:true,origins:fixture.personalFixture.map.origins}}:(fixture?.controllerPlan||fixture?.workFinanceV3)?{accountReader:null,sessionReady:()=>false}:{};}
// One original deadline; a late open is still joined to its real owner cleanup.
async function withinOriginalReadiness(operation,deadline,onLate){
 const remaining=deadline-performance.now();if(remaining<=0){Promise.resolve(operation).then(value=>onLate?.(value),()=>{});throw Error('Original readiness deadline exceeded.');}
 let timer,expired=false;const watched=Promise.resolve(operation).then(value=>{if(expired)void onLate?.(value);return value;});
 try{return await Promise.race([watched,new Promise((_,reject)=>{timer=setTimeout(()=>{expired=true;reject(Error('Original readiness deadline exceeded.'));},remaining);})]);}finally{clearTimeout(timer);}
}
export async function openElectronControllerFixture(fixture){
 const {openFixtureController}=await import('../src/compat/rust-host.mjs');
 let electronMeasurementSource;
 if(fixture.continuationV3){
  // The original Job supervisor observes GetProcessTimes before releasing the
  // owned root. Its runner publishes that identity after the ready frame.
  const ownerFile=await fixturePath(fixture.root,'continuation-electron-owner-v3.json'),deadline=fixture.measurementClockOrigin+fixture.continuationV3.plan.deadlines.readinessMs;let identity;
  while(performance.now()<deadline){try{const marker=await readFile(ownerFile+'.ready');if(marker.length!==0)throw Error('Invalid owner identity marker');const bytes=await readFile(ownerFile);if(bytes.length>4096)throw Error('Owner identity exceeds bound');identity=JSON.parse(bytes);break;}catch(error){if(error.code!=='ENOENT')throw error;await new Promise(resolve=>setTimeout(resolve,25));}}
  if(performance.now()>deadline||!identity||identity.schemaVersion!==1||identity.scope!=='supervisor-owned-electron-root'||identity.pid!==process.pid||identity.sessionId!==fixture.continuationV3.plan.sessionId||identity.planFileSha256!==fixture.continuationV3.planFileSha256||!/^[1-9][0-9]{0,19}$/.test(identity.creationFileTimeUtc??''))throw Error('Original supervisor process identity unavailable.');
  const ticks=BigInt(identity.creationFileTimeUtc),millis=(ticks-116444736000000000n)/10000n;if(ticks<116444736000000000n||millis>BigInt(Number.MAX_SAFE_INTEGER))throw Error('Original process creation time invalid.');
  const createdAt=new Date(Number(millis)).toISOString();
  electronMeasurementSource={plan:fixture.continuationV3.plan,planFileSha256:fixture.continuationV3.planFileSha256,phaseId:'phase-'+randomUUID(),applicationOwner:{id:'electron-'+randomUUID(),generation:fixture.generation,pid:process.pid,createdAt}};
 }

 if(electronMeasurementSource&&performance.now()>fixture.measurementClockOrigin+fixture.continuationV3.plan.deadlines.readinessMs)throw Error('Original readiness deadline exceeded before source open.');
 const deadline=electronMeasurementSource?fixture.measurementClockOrigin+fixture.continuationV3.plan.deadlines.readinessMs:null;
 const opening=openFixtureController({fixtureRoot:fixture.root,dataDir:fixture.profile,generation:fixture.generation,fixturePlan:fixture.controllerPlan,...(fixture.benchmark?{benchmarkPlan:fixture.benchmark.file}:{fixtureWorkload:electronMeasurementSource?'loaded-history':'idle-code'}),...(fixture.continuation?{continuation:fixture.continuation}:{}),...(electronMeasurementSource?{electronMeasurementSource}:{})});
 const owner=deadline===null?await opening:await withinOriginalReadiness(opening,deadline,late=>late.close().catch(()=>{}));
 try{if(electronMeasurementSource)await withinOriginalReadiness(owner.sourceReady,deadline);const attaching=attachElectronControllerFixture(owner,{historyInitialMessages:fixture.benchmark?.plan.historyInitialMessages??600,generation:fixture.generation});const view=deadline===null?await attaching:await withinOriginalReadiness(attaching,deadline,late=>late.close().catch(()=>{}));if(electronMeasurementSource&&performance.now()>deadline)throw Error('Original readiness deadline exceeded while opening source.');return{owner,measurementSource:electronMeasurementSource,view};}catch(error){await owner.close();throw error;}
}
export async function attachElectronControllerFixture(owner,{historyInitialMessages=600,generation=randomUUID()}={}){
 if(!owner?.fixture||!owner?.controller)throw Error('Guarded actual-controller fixture owner required.');
 if(![500,600].includes(historyInitialMessages))throw Error('Only fixed500/600 initial history views are allowed.');
 const {createRustHostAdapter}=await import('../src/compat/rust-host-adapter.mjs'),controller=owner.controller;
 const rawRead=controller.getState.bind(controller),rawSubscribe=controller.subscribe.bind(controller),rawHistory=controller.readChatHistory.bind(controller),listeners=new Set();
 const reads={historyPageReads:0,historyBodyReads:0};controller.readChatHistory=input=>{if(input?.messageId)reads.historyBodyReads++;else reads.historyPageReads++;return rawHistory(input);};
 const adapter=createRustHostAdapter({controller,generation});let workload=owner.fixture.diagnostics().workload,loaded=null,historyReceipt=null,closed,cursor,protocolPages=0,protocolBodyReads=0,readsBefore;
 const project=state=>state.task?.id===owner.fixture.taskIds.history&&(workload==='idle-code'||workload==='loaded-history'&&loaded)?{...state,task:{...state.task,messages:workload==='idle-code'?[]:loaded}}:state;
 controller.getState=()=>project(rawRead());controller.subscribe=listener=>{listeners.add(listener);const off=rawSubscribe(state=>listener(project(state)));return()=>{listeners.delete(listener);off();};};
 const contentHash=messages=>createHash('sha256').update(JSON.stringify(messages.map(m=>[m.id,m.role,m.at,m.text]))).digest('hex');
 async function loadUntil(target){
  if(!loaded){loaded=[];readsBefore={...reads};}
  while(loaded.length<target){const page=adapter.historyRead({taskId:owner.fixture.taskIds.history,...(cursor?{cursor}:{}),pageSize:Math.min(100,target-loaded.length)});protocolPages++;const messages=page.messages.map(message=>{let text=message.textPreview;if(message.previewIncomplete){text='';let bodyCursor;do{const body=adapter.messageTextRead({bodyRef:message.bodyRef,...(bodyCursor?{cursor:bodyCursor}:{})});protocolBodyReads++;text+=body.text;bodyCursor=body.nextCursor;}while(bodyCursor);}return{id:message.id,role:message.role,at:message.at,text};});loaded=[...messages,...loaded];cursor=page.nextCursor;if(!cursor||!messages.length)break;}
  if(loaded.length!==target)throw Error('Actual controller did not return the fixed complete history view.');
  historyReceipt={source:'actual-controller-protocol-adapter',protocolPageSize:100,protocolPages,protocolBodyReads,historyPageReads:reads.historyPageReads-readsBefore.historyPageReads,historyBodyReads:reads.historyBodyReads-readsBefore.historyBodyReads,loadedIds:loaded.map(m=>m.id),bodySha256:contentHash(loaded)};
 }
 const publish=()=>{for(const listener of listeners)listener(controller.getState());};
 async function setViewPhase(next){
  if(!['idle-code','loaded-history','streaming'].includes(next))throw Error('Unknown fixed view phase.');
  workload=next;
  if(next==='loaded-history'&&!loaded)await loadUntil(historyInitialMessages);
  publish();return{workload,taskId:controller.getState().task?.id,loadedMessages:controller.getState().task?.messages.length};
 }
 // V3 uses the same actual controller adapter, but retains an explicit moving
 // window. This yields source facts only; callers must separately witness UI paint.
 async function prependMeasuredHistory(){
  if(historyInitialMessages!==600||workload!=='loaded-history'||loaded?.length!==600||rawRead().task?.id!==owner.fixture.taskIds.history||!cursor)throw Error('Measured rolling history is not ready.');
  const taskId=owner.fixture.taskIds.history,stamp=controller.readChatHistoryRevision(taskId);
  if(stamp?.status!=='current')throw Error('History revision unavailable.');
  const before=loaded.map(m=>m.id),first=before[0],removed=before.slice(500),expected=before.slice(0,500),previousCursor=cursor;
  if(new Set(before).size!==600||removed.length!==100)throw Error('Invalid history window.');
  loaded=loaded.slice(0,500);
  try{await loadUntil(600);}catch(error){throw Error('Rolling history read unresolved: '+error.message);}
  const after=loaded.map(m=>m.id),afterStamp=controller.readChatHistoryRevision(taskId),added=after.filter(id=>!before.includes(id));
  if(JSON.stringify(stamp)!==JSON.stringify(afterStamp)||after.length!==600||new Set(after).size!==600||added.length!==100||after[0]===first||expected.some((id,i)=>after[i+100]!==id)||cursor===previousCursor)throw Error('Rolling history source changed or page identity invalid.');
  publish();
  return Object.freeze({source:'actual-controller-protocol-adapter',taskId,generation,historyRevision:stamp,beforeIds:before,afterIds:after,removedIds:removed,addedIds:added,beforeFirst:first,afterFirst:after[0],loadedCount:after.length,total:rawHistory({taskId,limit:1}).total,historyReceipt});
 }
 return{controller,setViewPhase,prependMeasuredHistory,async prependHistory(){if(historyInitialMessages!==500||workload!=='loaded-history'||loaded?.length!==500||controller.getState().task?.id!==owner.fixture.taskIds.history)throw Error('Fixed once-only100-message prepend is unavailable.');const beforeCount=loaded.length,beforeIds=loaded.map(m=>m.id),beforeContentSha256=contentHash(loaded);await loadUntil(600);publish();return{source:'actual-controller-protocol-adapter',taskId:owner.fixture.taskIds.history,generation,beforeCount,afterCount:loaded.length,beforeIds,afterIds:loaded.map(m=>m.id),beforeContentSha256,afterContentSha256:contentHash(loaded),historyReceipt};},async select(next,options){await owner.fixture.select(next,options);return setViewPhase(next);},diagnostics:()=>({...owner.fixture.diagnostics(),historyReceipt,projection:'actual-controller protocol history cache; no corpus overlay'}),close(){return closed??=(async()=>{listeners.clear();await owner.close();await adapter.close();})();}};
}
export async function loadElectronPilotFixture(environment=process.env){
 const requested=environment.MUSEBENCH_RUST_FIXTURE_ROOT;
 const sourceCpuProfile=environment.MUSEBENCH_FIXTURE_SOURCE_CPU_PROFILE;
 if(sourceCpuProfile!==undefined&&sourceCpuProfile!=='1')throw Error('Invalid explicit fixture CPU diagnostic option.');
 if(!requested){if(environment.MUSEBENCH_CONTINUATION_PLAN||environment.MUSEBENCH_CONTINUATION_WORK_FINANCE_V3_PLAN_SHA256||sourceCpuProfile)throw Error('Continuation requires a marked fixture root.');return null;}
 if(environment.MUSEBENCH_RUST_FIXTURE_ALLOW!=='synthetic-only')throw Error('Fixture mode requires explicit synthetic-only authorization.');
 const profile=environment.MUSEBENCH_DATA_DIR;
 if(!profile||!path.isAbsolute(profile))throw Error('Fixture mode requires an explicit disposable profile.');
 const relative=path.relative(requested,profile);if(!relative.startsWith('profiles'+path.sep))throw Error('Fixture profile must be inside the marked profiles directory.');
 const profilePath=await fixturePath(requested,relative);if(!(await lstat(profilePath)).isDirectory())throw Error('Fixture profile must be an existing directory.');await fixturePath(requested,path.relative(requested,environment.MUSEBENCH_PROJECTS_DIR??''));
 if(environment.MUSEBENCH_CONTINUATION_WORK_FINANCE_V3_PLAN_SHA256){
  if(sourceCpuProfile||environment.MUSEBENCH_CONTINUATION_V3_PLAN_SHA256||environment.MUSEBENCH_CONTINUATION_PLAN||environment.MUSEBENCH_RUST_BENCHMARK_PLAN||environment.MUSEBENCH_RUST_FIXTURE_PLAN||environment.MUSEBENCH_RUST_FIXTURE_MODE||environment.MUSEBENCH_RUST_FIXTURE_BROWSER_ORIGINS)throw Error('Prepared Work/Finance cannot combine other fixture modes.');
  const {admitElectronWorkFinanceEntry}=await import('./continuation-work-finance-v3-entry.mjs');
  return admitElectronWorkFinanceEntry({root:requested,profile:profilePath,rawPlanSha256:environment.MUSEBENCH_CONTINUATION_WORK_FINANCE_V3_PLAN_SHA256,environment});
 }
 let continuation=null,continuationV3=null,measurementClockOrigin=null;
 if(environment.MUSEBENCH_CONTINUATION_V3_PLAN_SHA256){
  if(environment.MUSEBENCH_CONTINUATION_PLAN||environment.MUSEBENCH_RUST_BENCHMARK_PLAN||environment.MUSEBENCH_RUST_FIXTURE_PLAN||environment.MUSEBENCH_RUST_FIXTURE_MODE)throw Error('V3 fixture cannot combine other plans.');
  const {admitElectronCodeV3}=await import('./continuation-code-v3-admission.mjs');
  continuationV3=await admitElectronCodeV3({root:requested,profile:profilePath,rawPlanSha256:environment.MUSEBENCH_CONTINUATION_V3_PLAN_SHA256});
  measurementClockOrigin=performance.now();
 }
 if(environment.MUSEBENCH_CONTINUATION_PLAN){
  if(environment.MUSEBENCH_RUST_BENCHMARK_PLAN||environment.MUSEBENCH_RUST_FIXTURE_PLAN||environment.MUSEBENCH_RUST_FIXTURE_MODE)throw Error('Continuation cannot combine legacy fixture plans.');
  const {readContinuationPlan}=await import('../src/compat/continuation-workload-fixture.mjs');
  continuation=await readContinuationPlan({fixtureRoot:requested,dataDir:profilePath,file:environment.MUSEBENCH_CONTINUATION_PLAN,target:'electron'});
 }
 if(sourceCpuProfile&&continuationV3?.plan.profileId!=='code-active120')throw Error('CPU sampling requires the explicit active Electron fixture.');
 const controllerPlan=continuation||continuationV3?'code-history-streams-v1':environment.MUSEBENCH_RUST_FIXTURE_PLAN;
 if(controllerPlan!==undefined&&controllerPlan!=='code-history-streams-v1')throw Error('Unsupported controller fixture plan.');
 const mode=environment.MUSEBENCH_RUST_FIXTURE_MODE??(controllerPlan?'native-code':null);
 if(mode!==null&&(!controllerPlan||!['native-code','mixed-webview'].includes(mode)))throw Error('Explicit controller plan and supported fixture mode required.');
 let browserOrigins=[];if(environment.MUSEBENCH_RUST_FIXTURE_BROWSER_ORIGINS!==undefined){
  if(mode!=='mixed-webview')throw Error('Fixture browser origins are permitted only in mixed-webview mode.');
  try{browserOrigins=JSON.parse(environment.MUSEBENCH_RUST_FIXTURE_BROWSER_ORIGINS);}catch{throw Error('Invalid loopback fixture origin list.');}
  if(!Array.isArray(browserOrigins)||!browserOrigins.length||browserOrigins.length>2||new Set(browserOrigins).size!==browserOrigins.length||browserOrigins.some(origin=>{try{const url=new URL(origin);return url.protocol!=='http:'||url.hostname!=='127.0.0.1'||!url.port||url.origin!==origin;}catch{return true;}}))throw Error('Only exact HTTP loopback fixture origins are allowed.');
 }
 if(mode==='mixed-webview'&&!browserOrigins.length)throw Error('Mixed-webview fixture requires exact loopback origins.');
 let benchmark=null;if(environment.MUSEBENCH_RUST_BENCHMARK_PLAN){if(!controllerPlan)throw Error('Benchmark requires the shared actual-controller fixture plan.');const {readBenchmarkPlan}=await import('./rust-migration-benchmark-contract.mjs');benchmark=await readBenchmarkPlan({fixtureRoot:requested,file:environment.MUSEBENCH_RUST_BENCHMARK_PLAN});if(benchmark.plan.mode!==mode)throw Error('Benchmark mode mismatch.');}
 const generation=environment.MUSEBENCH_RUST_FIXTURE_GENERATION??benchmark?.plan.generation??randomUUID();if(benchmark&&benchmark.plan.generation!==generation)throw Error('Benchmark generation mismatch.');
 const manifest=JSON.parse(await readFile(await fixturePath(requested,'manifest.json'),'utf8'));
 const messages=controllerPlan?[]:JSON.parse(await readFile(await fixturePath(requested,manifest.paths.messages),'utf8'));
 const streams=controllerPlan?[]:JSON.parse(await readFile(await fixturePath(requested,manifest.paths.streams),'utf8'));
 const blocked=()=>{throw Error('Real runtime/provider calls are disabled in the synthetic migration fixture.');};
 const runtimeFactory=()=>({snapshot:()=>({status:'unavailable',reason:'Synthetic migration fixture; provider execution disabled',binary:null,sdkVersion:'fixture',liveVerified:false,permissionVerified:false}),subscribe:()=>()=>{},disconnect:async()=>{},connect:blocked,send:blocked,decide:blocked,answerInput:blocked,steer:blocked,forkSession:blocked,compact:blocked});
 const personalFixture=continuation?.plan.workload==='personal'?await (await import('../src/compat/personal-fixture.mjs')).startPersonalFixture({enabled:true}):null;
 if(personalFixture)browserOrigins=Object.values(personalFixture.map.origins);
 return{root:requested,profile:profilePath,sourceCpuProfile:sourceCpuProfile==='1',controllerPlan,generation,mode,benchmark,continuation,continuationV3,measurementClockOrigin,personalFixture,browserOrigins,preloadPersonal:!controllerPlan,networkAllowed(url){try{const parsed=new URL(url);return (mode==='mixed-webview'||personalFixture!==null)&&parsed.protocol==='http:'&&browserOrigins.includes(parsed.origin);}catch{return false;}},manifest,messages,streams,runtimeFactory,discoverModels:async()=>[],networkDenied:[],
  async prepare(controller){
   if(controllerPlan)throw Error('Actual controller fixture requires its guarded opener; legacy presentation overlay is forbidden.');
   const project=await fixturePath(requested,'project');
   if(controller.getState().activeProject?.root!==project)await controller.dispatch({type:'openProject',path:project});
   if(!controller.getState().task)await controller.dispatch({type:'newTask',request:'Synthetic baseline chat',mode:'manual'});
   const original=controller.getState.bind(controller),listeners=new Set();let workload='idle-code',streamStart=0;
   const read=()=>{const state=original();if(workload==='idle-code')return state;
    const loaded=messages.slice(-600).map(message=>({...message}));
    if(workload==='streaming'){const elapsed=performance.now()-streamStart;for(const schedule of streams){const chunks=schedule.events.filter(e=>e.atMs<=elapsed%120000).map(e=>e.text).join('');loaded.push({id:'stream-'+schedule.id,role:'assistant',at:'2026-11-05T00:00:00.000Z',text:chunks||'Streaming fixture…'});}}
    return{...state,task:{...state.task,messages:loaded,title:'Synthetic '+workload}};
   };
   controller.getState=read;const subscribe=controller.subscribe.bind(controller);controller.subscribe=fn=>{listeners.add(fn);const off=subscribe(()=>fn(read()));return()=>{listeners.delete(fn);off();};};
   let timer;const publish=()=>{for(const listener of listeners)listener(read());};
   globalThis.musebenchRustFixture={capabilities:manifest.capabilities,select(work){if(!['idle-code','loaded-history','streaming'].includes(work))throw Error('Unsupported fixture workload');clearInterval(timer);workload=work;streamStart=performance.now();if(work==='streaming')timer=setInterval(publish,100);publish();return{workload,loadedMessages:read().task?.messages.length};},diagnostics:()=>({workload,providerRequests:0})};
   const close=controller.close.bind(controller);controller.close=()=>{clearInterval(timer);return close();};
  }
 };
}
