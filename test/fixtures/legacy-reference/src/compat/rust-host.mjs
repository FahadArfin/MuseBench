import {sqliteFilePath} from '../shared/sqlite-path.mjs';
import {lstat,realpath,readFile,mkdir,open,unlink} from 'node:fs/promises';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import {randomUUID,createHash} from 'node:crypto';
import {performance} from 'node:perf_hooks';
import {PassThrough} from 'node:stream';
import {validateMeasurementRunPlan} from './continuation-measurement-contract2.mjs';
import {sameSourceFileIdentity} from './continuation-source-binding.mjs';
import {verifyFilesBounded} from '../../scripts/rust-pilot-artifact.mjs';
import {FrameDecoder,encodeFrame,encodeSensitiveFrame,validateRequest,identifier,HostError,PROTOCOL,MAX_IN_FLIGHT,MAX_QUEUE_BYTES} from '../shared/native-host-protocol.mjs';
import {createRustHostAdapter} from './rust-host-adapter.mjs';
import {validateCodeRequest} from '../shared/native-code-protocol.mjs';
import {createRustCodeAdapter} from './rust-code-adapter.mjs';
import {validateWorkEnvelope,workHostError,createWorkHostEndpoint} from './work-host-endpoint.mjs';
import {validateFinanceEnvelope,validateFinanceNativeEnvelope,financeHostError} from './finance-host-endpoint.mjs';
import {createFinanceKeyTransport} from './finance-protection.mjs';
import {createNativeSemanticTransport} from './native-semantic-transport.mjs';
import {createEditorHostEndpoint,validateEditorEnvelope,editorHostError} from './editor-host-endpoint.mjs';
import {validateSettingsEnvelope,settingsHostError} from './settings-host-endpoint.mjs';
import {createSchedulesHostEndpoint,validateSchedulesEnvelope,schedulesHostError} from './schedules-host-endpoint.mjs';
import {validateRetainedEnvelope,retainedHostError} from './retained-services-host-endpoint.mjs';
import {createPersonalHostEndpoint,validatePersonalEnvelope} from './personal-host-endpoint.mjs';
import {createNativeFileTransfer} from './native-file-transfer.mjs';
import {createNativeFileEndpoint,validateNativeFileEnvelope} from './native-file-endpoint.mjs';
import {createCodePlatformBinding} from './code-platform-binding.mjs';
import {createNativePlatformHost} from './native-platform-host.mjs';

const OWNER='.rust-host-owner.json',PARENT_OWNER='.rust-profile-owner.json',RUST_LOCK='.musebench-pilot-owner.lock';
// Domain factories are inert until the existing route opens that owner. In
// particular, private Code startup must not load Settings, Sites/Spaces/Mobile,
// Finance or Personal fixture dependencies that it never uses. The module
// loader still caches each import, and all existing owner checks/close paths
// remain in the original factories. Ordinary Electron does not use this host.
async function openFixtureFinance(options){const {openFixtureFinance}=await import('./finance-fixture.mjs');return openFixtureFinance(options);}
async function openFixtureSettings(options){const {openFixtureSettings}=await import('./settings-fixture.mjs');return openFixtureSettings(options);}
async function openFixtureRetainedServices(options){const {openFixtureRetainedServices}=await import('./retained-services-fixture.mjs');return openFixtureRetainedServices(options);}
const exists=async file=>{try{await lstat(file);return true;}catch(e){if(e.code==='ENOENT')return false;throw e;}};
function blockedFixtureRuntime(){
 const blocked=()=>{throw Error('Provider execution is disabled in the Rust fixture host.');};
 return {snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[],reason:'Synthetic fixture only'}),statusSnapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:blocked,send:blocked,decide:blocked,answerInput:blocked,steer:blocked,forkSession:blocked,compact:blocked};
}
async function checkFixtureComponent(component){
 try{
  if((await lstat(component)).isSymbolicLink())throw Error('Fixture links and junctions are forbidden.');
 }catch(error){if(error.code!=='ENOENT')throw error;}
}
async function noLinks(file,pass){
 let component=path.parse(file).root;
 for(const part of path.relative(component,file).split(path.sep).filter(Boolean)){
  component=path.join(component,part);
  let checked=pass?.get(component);
  if(!checked){
   checked=checkFixtureComponent(component);
   pass?.set(component,checked);
  }
  // Check parents before reading descendants, including when sharing an in-flight check.
  await checked;
 }
}
export async function validateFixtureProfile({fixtureRoot,dataDir}){
 if(typeof fixtureRoot!=='string'||!path.isAbsolute(fixtureRoot)||typeof dataDir!=='string'||!path.isAbsolute(dataDir))throw Error('Explicit absolute fixture root and profile are required.');
 await noLinks(fixtureRoot);const canonical=await realpath(fixtureRoot);if(path.resolve(fixtureRoot)!==canonical)throw Error('Canonical fixture root required.');
 await noLinks(path.join(canonical,'.musebench-rust-pilot-fixture.json'));const marker=JSON.parse(await readFile(path.join(canonical,'.musebench-rust-pilot-fixture.json'),'utf8'));
 if(marker.schemaVersion!==1||marker.purpose!=='MuseBench disposable Rust migration fixture'||marker.seed!==20261105)throw Error('Invalid disposable fixture marker.');
 const relative=path.relative(canonical,path.resolve(dataDir)),parts=relative.split(path.sep);if(parts.length!==2||parts[0]!=='profiles'||!parts[1]||parts[1]==='..'||path.isAbsolute(relative))throw Error('Fixture profile must be profiles/<unique run>.');
 await noLinks(dataDir);return{fixtureRoot:canonical,dataDir:path.resolve(dataDir)};
}
// Static fixture-boundary validation, before each SQLite read/open. This does
// not claim protection against a hostile concurrent same-user path replacement.
export async function validateFixtureSqliteFiles(dataDir){
 const database=path.join(dataDir,'musebench.sqlite');
 await noLinks(dataDir);
 for(const file of [database,database+'-wal',database+'-shm',database+'-journal']){
  let info;try{info=await lstat(file);}catch(error){if(error.code==='ENOENT')continue;throw error;}
  if(info.isSymbolicLink())throw Error('Fixture links and junctions are forbidden.');
  if(!info.isFile()||info.nlink!==1)throw Error('SQLite entries must be regular single-link files.');
 }
}

async function validateControllerProjects(dataDir,fixtureRoot){
 const validate=async (project,pass)=>{if(!project)return;const rel=path.relative(fixtureRoot,project.root);if(path.isAbsolute(rel)||rel==='..'||rel.startsWith('..'+path.sep))throw Error('Persisted project escapes fixture root.');await noLinks(project.root,pass);};
 await validateFixtureSqliteFiles(dataDir);
 const database=path.join(dataDir,'musebench.sqlite');
 if(await exists(database)){
  const {DatabaseSync}=await import('node:sqlite');const inspection=new DatabaseSync(sqliteFilePath(database),{readOnly:true});
  try {
   const saved=inspection.prepare('SELECT json FROM app WHERE id=1').get();
   if(saved){
    const state=JSON.parse(saved.json);
    // The closed Work profile can contain a different project root per item.
    // Finish every path and reparse-point check before opening its controller.
    const pass=new Map();
    await verifyFilesBounded([...(state.projects??[]),state.activeProject],project=>validate(project,pass));
   }
  } finally {inspection.close();}
 }
 return validate;
}

async function openFixtureWork({dataDir,fixtureRoot,generation,nativeFiles,continuation}){
 const workDataDir=path.join(dataDir,'work'),projectsDir=path.join(dataDir,'workspaces');
 await noLinks(workDataDir);await noLinks(projectsDir);
 await validateControllerProjects(path.join(workDataDir,'controller'),fixtureRoot);
 const [
  {createWorkService},{createDesktopWorkStudio},{createWorkServiceAdapter},
  {createWorkRenderIntegration},{loadWorkRenderRuntimeConfig},{createEditorServiceAdapter},{createWorkPresenterHost}
 ]=await Promise.all([
  import('../work/index.mjs'),import('../../electron/work-studio.mjs'),import('./work-service-adapter.mjs'),
  import('./work-render-integration.mjs'),import('./work-render-runtime-config.mjs'),
  import('./editor-service-adapter.mjs'),import('./work-presenter-host.mjs')
 ]);
 // The profile and fixture were validated by host bootstrap. Runtime paths come
 // solely from the trusted sealed package or explicit fixed checkout loader.
 // Optional retained/media qualification must not delay the bounded Code hello.
 const runtime={};
 const runtimeLoader=async({signal})=>Object.assign(runtime,await loadWorkRenderRuntimeConfig({allowFixtureDevelopment:true,signal}));
 const stagingRoot=path.join(workDataDir,'render-staging'),artifactRoot=path.join(workDataDir,'render-artifacts');
 await noLinks(stagingRoot);await noLinks(artifactRoot);
 const work=await createWorkService({dataDir:workDataDir,projectsDir,runtime:blockedFixtureRuntime()});
 let studio,renderIntegration,adapter,endpoint,editor,editorEndpoint,closing,continuationMedia;
 async function closeOwners(){
  const errors=[];
  // Every constructed owner is joined, including after partial initialization
  // or a prior owner's close failure, before the outer profile can be released.
  for(const close of [()=>continuationMedia?.close(),()=>editorEndpoint?.close(),()=>editor?.close(),()=>endpoint?endpoint.close():adapter?.close(),()=>renderIntegration?.close(),()=>studio?.close(),()=>work.close()])try{await close();}catch(error){errors.push(error);}
  if(errors.length)throw new AggregateError(errors,'Work owners did not all close cleanly.');
 }
 try{
  let mediaFixture=false;
  if(continuation){const planFile=continuation.file;if(path.resolve(planFile)!==path.join(dataDir,'benchmark-plan.json'))throw Error('Fixed continuation plan required.');await noLinks(planFile);const info=await lstat(planFile);if(!info.isFile()||info.nlink!==1||info.size>16384)throw Error('Bounded continuation plan required.');const {validateContinuationPlan}=await import('./continuation-workload-fixture.mjs');mediaFixture=validateContinuationPlan(JSON.parse(await readFile(planFile,'utf8')),'native').workload==='work-encoding';}
  renderIntegration=await createWorkRenderIntegration({work,generation,stagingRoot,artifactRoot,runtimeLoader,...(mediaFixture?{timeoutMs:45000}:{})});
  studio=await createDesktopWorkStudio({dataDir:path.join(workDataDir,'studio'),work,mediaCapabilities:renderIntegration.mediaCapabilities??{available:false,mp4:false,gif:false,reasons:['The sealed native media runtime is unavailable.']},retainedRender:renderIntegration.studioHooks,...(nativeFiles?{dialog:nativeFiles.workDialog,decodeImage:async input=>{
   const {decodeNativeWorkRaster}=await import('./native-work-raster.mjs');
   return decodeNativeWorkRaster(input);
  }}:{})});
  if(continuation){const {attachContinuationMediaHost}=await import('./continuation-media-host.mjs');continuationMedia=await attachContinuationMediaHost({dataDir,generation,work,studio,renderIntegration,runtime,planFile:continuation.file,expectedPlanSha256:continuation.planSha256});}
  adapter=createWorkServiceAdapter({work,studio,generation,renderIntegration,studioCapabilities:['templates','brands','assets','jobs','commit','exportCapabilities','export','cancelJob',...(nativeFiles?['importAssets','relinkAsset','importOffice','packageImport']:[])]});
  endpoint=createWorkHostEndpoint({adapter,generation});
  editor=createEditorServiceAdapter({work:adapter,generation,assetStore:studio.assets,readRevision:async({itemId})=>(await work.readWorkDocument(itemId)).revision,readDocument:async itemId=>(await work.readWorkDocument(itemId)).document,contextAuthority:{brands:command=>studio.dispatch(command),presenterFactory:({resolveAsset})=>{renderIntegration.requireRuntime();return createWorkPresenterHost({stagingRoot,electronPath:runtime.electronPath,helperPath:runtime.helperPath,entryPath:path.join(path.dirname(runtime.entryPath),'work-presenter-fixture-main.mjs'),resolveAsset});}}});
  editorEndpoint=createEditorHostEndpoint({editor,generation,readDocument:async itemId=>(await work.readWorkDocument(itemId)).document});
 }catch(error){try{await closeOwners();}catch(cleanup){throw new AggregateError([error,cleanup],'Work initialization and cleanup failed.');}throw error;}
 let importSequence=0;
 return {...endpoint,editorEndpoint,readRevision:async itemId=>(await work.readWorkDocument(itemId)).revision,
  acquireOwnedOutput:(binding,jobId)=>renderIntegration.acquireOwnedOutput(binding,jobId),
  importFile:command=>endpoint.request({protocol:2,generation,kind:'domain.request',domain:'work',requestId:`native-file-import-${++importSequence}`,method:command.type==='importAssets'||command.type==='relinkAsset'?'work.assets.command':'work.item.command',params:command}),
  close(){return closing??=closeOwners();}};
}
const guardedFixtureSources=new WeakMap(),guardedHistoryAdapters=new WeakMap();
// One lexical source-owned barrier; tokens cannot be supplied over any wire.
function createHistorySourceBarrier(){
 const active=new Set(),waiters=new Set();let stopped=false,failed=false;
 return Object.freeze({acquire(){if(stopped||active.size>=64)throw new HostError('unavailable','Guarded source unavailable.');const token=Object.freeze({});active.add(token);return token;},
  assert(token){if(stopped||!active.has(token))throw new HostError('unavailable','Guarded source unavailable.');},
  acquireDrain(){if(active.size>=64)throw new HostError('unavailable','Guarded drain unavailable.');const token=Object.freeze({});active.add(token);return token;},
  assertDrain(token){if(!active.has(token))throw new HostError('unavailable','Guarded drain unavailable.');},
  release(token,ok){if(!active.delete(token))throw new HostError('unknown','Guarded operation release mismatch.');if(ok!==true)failed=true;if(!active.size){for(const done of waiters)done();waiters.clear();}},
  stop(){stopped=true;},async join(){if(active.size)await new Promise(resolve=>waiters.add(resolve));return !failed;}});
}
// A private request is captured before any asynchronous work or filesystem mutation.
function captureMeasurementSource(input,expectedTarget='native') {
 const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&[Object.prototype,null].includes(Object.getPrototypeOf(v))&&Reflect.ownKeys(v).length===keys.length&&keys.every(k=>{const d=Object.getOwnPropertyDescriptor(v,k);return d&&d.enumerable&&Object.hasOwn(d,'value');});
 if(!exact(input,['plan','planFileSha256','phaseId','applicationOwner'])||!exact(input.applicationOwner,['id','generation','pid','createdAt']))throw Error('Invalid private measurement fields.');
 // The contract validator rejects accessors, symbols, cycles, sparse arrays and excessive data.
 validateMeasurementRunPlan(input.plan);
 const text=v=>typeof v==='string'&&v.length>0&&Buffer.byteLength(v)<=160&&!/[\x00-\x1f\x7f]/.test(v);
 const a=input.applicationOwner;
 if(typeof input.planFileSha256!=='string'||!/^[a-f0-9]{64}$/.test(input.planFileSha256)||!text(input.phaseId)||!text(a.id)||!text(a.generation)||!Number.isSafeInteger(a.pid)||a.pid<=0||typeof a.createdAt!=='string'||!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/.test(a.createdAt)||new Date(a.createdAt).toISOString()!==a.createdAt||input.plan.target!==expectedTarget||(expectedTarget==='electron'&&a.pid!==process.pid))throw Error('Invalid private measurement identity.');
 return structuredClone(input);
}
export async function openFixtureController({fixtureRoot,dataDir,generation,ownerCapability,fixturePlan,fixtureWorkload='loaded-history',benchmarkPlan,codeRuntimeFixture,continuation,measurementSource,electronMeasurementSource,fixturePreparationSourcePolicy}={}){
 if(measurementSource!==undefined&&electronMeasurementSource!==undefined)throw Error('Measurement source modes cannot be combined.');
 if(fixturePreparationSourcePolicy!==undefined&&(fixturePreparationSourcePolicy!=='guarded-code-v3'||ownerCapability!==undefined||measurementSource!==undefined||electronMeasurementSource!==undefined||fixturePlan!=='code-history-streams-v1'||fixtureWorkload!=='loaded-history'||benchmarkPlan!==undefined||codeRuntimeFixture!==undefined||continuation!==undefined))throw Error('Invalid fixed source preparation mode.');
 const electronSource=electronMeasurementSource!==undefined;
 const sourceRequest=electronSource?captureMeasurementSource(electronMeasurementSource,'electron'):measurementSource===undefined?null:captureMeasurementSource(measurementSource);
 const workFinance=sourceRequest?.plan.target==='native' && sourceRequest.plan.kind==='interactive' && sourceRequest.plan.profileId==='work-finance-active120';
 if(sourceRequest&&(fixturePlan!==(workFinance?undefined:'code-history-streams-v1')||fixtureWorkload!=='loaded-history'||benchmarkPlan!==undefined||codeRuntimeFixture!==undefined||continuation!==undefined))throw Error('Invalid private measurement mode.');
 identifier(generation,'generation');const checked=await validateFixtureProfile({fixtureRoot,dataDir});fixtureRoot=checked.fixtureRoot;dataDir=checked.dataDir;
 if(!['idle-code','loaded-history','streaming'].includes(fixtureWorkload)||fixturePlan===undefined&&fixtureWorkload!=='loaded-history')throw Error('Explicit fixture plan and known workload required.');
 if(benchmarkPlan&&(!fixturePlan||fixtureWorkload!=='loaded-history'))throw Error('Benchmark requires the explicit shared fixture plan and controls its own workload.');
 if(codeRuntimeFixture!==undefined&&(codeRuntimeFixture!=='closed-v1'||fixturePlan!==undefined||benchmarkPlan!==undefined))throw Error('Closed runtime fixture requires its exact mode without another fixture plan.');
 if(continuation){
  if(fixturePlan!=='code-history-streams-v1'||benchmarkPlan||codeRuntimeFixture||path.resolve(continuation.file??'')!==path.join(dataDir,'benchmark-plan.json'))throw Error('Explicit continuation source fixture identity required.');
  await noLinks(continuation.file);const info=await lstat(continuation.file);if(!info.isFile()||info.nlink!==1||info.size>16384)throw Error('Bounded continuation source plan required.');
  const {validateContinuationPlan,continuationHash}=await import('./continuation-workload-fixture.mjs');validateContinuationPlan(continuation.plan);
  if(continuationHash(await readFile(continuation.file))!==continuation.planSha256)throw Error('Continuation plan changed before source owner opened.');
 }
 const parentFile=path.join(dataDir,PARENT_OWNER),lockFile=path.join(dataDir,RUST_LOCK);let appPid=process.pid;
 if(ownerCapability){
  await noLinks(parentFile);const proof=JSON.parse(await readFile(parentFile,'utf8'));
  if(proof.schemaVersion!==1||proof.capability!==ownerCapability||proof.generation!==generation||proof.dataDir!==dataDir||!Number.isSafeInteger(proof.pid)||proof.pid<=0||!await exists(lockFile))throw Error('Invalid inherited profile owner capability.');
  try{process.kill(proof.pid,0);}catch{throw Error('Inherited profile owner is unavailable.');}
  appPid=proof.pid;
 }else if(await exists(parentFile)||await exists(lockFile))throw Error('Rust profile lease requires an inherited owner capability.');
 await mkdir(dataDir,{recursive:true});await noLinks(dataDir);if(await realpath(dataDir)!==dataDir)throw Error('Canonical profile required.');
 const ownerFile=path.join(dataDir,OWNER),capability=randomUUID(),record={schemaVersion:1,generation,dataDir,capability,pid:process.pid};let owner;
 try{owner=await open(ownerFile,'wx');}catch(e){if(e.code==='EEXIST')throw Error('Fixture host owner lease already exists; confirmed cleanup required.');throw e;}
 let ownerIdentity;try{await owner.writeFile(JSON.stringify(record));await owner.sync();if(sourceRequest){ownerIdentity=await owner.stat({bigint:true});if(ownerIdentity.ino<=0n||ownerIdentity.nlink!==1n)throw Error('Private source lease identity unavailable.');}}finally{await owner.close();}
 let controller,fixture,benchmark,closed,continuationLifecycle,preparedClose,sourceBinding,sourceOwner,sourceAdapter,sourceDrain,sourceClose,guardedHistoryEndpoint,idlePrepared;const privateSourceIdentity={id:'source-'+randomUUID(),generation};const historyBarrier=sourceRequest?createHistorySourceBarrier():null;
 const recordBytes=JSON.stringify(record);let released=false;
 const witness=async()=>{if(released)throw Error('Fixture lease already released.');await noLinks(ownerFile);const info=await lstat(ownerFile,{bigint:true});if(!info.isFile()||info.nlink!==1n||!sameSourceFileIdentity(ownerIdentity,info)||await readFile(ownerFile,'utf8')!==recordBytes)throw Error('Fixture owner lease changed; cleanup unknown.');};
 const prepareClose=()=>preparedClose??=(async()=>{await continuationLifecycle?.capture();})();
 const release=async()=>{if(sourceRequest){await witness();await unlink(ownerFile);released=true;return;}await noLinks(ownerFile);const current=JSON.parse(await readFile(ownerFile,'utf8'));if(current.capability!==capability||current.generation!==generation)throw Error('Fixture owner lease changed; cleanup unknown.');await unlink(ownerFile);};
 try{
  if(sourceRequest){
   const {readContinuationSourceBinding}=await import('./continuation-source-binding.mjs');
   sourceBinding=await readContinuationSourceBinding({fixtureRoot,dataDir,planFileSha256:sourceRequest.planFileSha256,sourceOwner:privateSourceIdentity,applicationOwner:sourceRequest.applicationOwner,phaseId:sourceRequest.phaseId},{expectedTarget:electronSource?'electron':'native'});
   if(JSON.stringify(sourceBinding.plan)!==JSON.stringify(sourceRequest.plan)||sourceBinding.planSha256!==createHash('sha256').update(JSON.stringify(sourceRequest.plan)).digest('hex'))throw Error('Private measurement plan binding mismatch.');
   await witness();
  }
  await validateFixtureSqliteFiles(dataDir);
  let benchmarkDefinition;if(benchmarkPlan){const {loadFixtureBenchmarkPlan}=await import('./rust-fixture-benchmark.mjs');benchmarkDefinition=await loadFixtureBenchmarkPlan({fixtureRoot,dataDir,benchmarkPlan,generation});}
  // Corpus paths, hashes and bounds are validated before any controller opens.
  if(fixturePlan!==undefined){const {loadCodeFixturePlan}=await import('./rust-code-fixture-plan.mjs');fixture=await loadCodeFixturePlan({fixtureRoot,dataDir,fixturePlan,...(sourceBinding?.kind==='guarded-code-source'?{sourcePolicyId:sourceBinding.plan.sourcePolicy.id}:fixturePreparationSourcePolicy==='guarded-code-v3'?{sourcePolicyId:(await import('./continuation-code-source-policy.mjs')).CODE_SOURCE_POLICY.id}:{})});}
  // Validation and single-writer ownership precede this import and all controller initialization.
  const {createController}=await import('../controller/index.mjs');
  const runtime=blockedFixtureRuntime();
  const runtimeFactory=codeRuntimeFixture==='closed-v1'?(await import('./rust-runtime-fixture.mjs')).createClosedRuntimeFixture({fixtureRoot}):undefined;
  const projectsDir=path.join(fixtureRoot,'project');await noLinks(projectsDir);if(!await exists(projectsDir))throw Error('Owned fixture project is missing.');
  // Controller startup scans persisted projects. Inspect those paths before construction,
  // so an edited disposable database cannot redirect startup into personal files.
  const validateProject=await validateControllerProjects(dataDir,fixtureRoot);
  const options={dataDir,projectsDir,newProjectsDir:projectsDir,fixtureTutorialPreview:!sourceRequest,...(runtimeFactory?{runtimeFactory}:{runtime}),discoverModels:async()=>[],schedulePollMs:0};
  await validateFixtureSqliteFiles(dataDir);
  controller=fixture?await fixture.openController({createController,options}):await createController(options);
  // Persisted fixture project paths are allowed only within this same marked fixture root.
  for(const project of controller.getState().projects)await validateProject(project);
  if(workFinance){
   // This preparation contains the original Work and Finance stores only.
   // Create the real blocked-runtime composer in its marked project at launch.
   await witness();
   if(controller.getState().task)throw Error('Expected a fresh prepared Work/Finance composer.');
   const project=await controller.dispatch({type:'openProject',path:projectsDir});
   if(project.error||project.activeProject?.root!==projectsDir)throw Error('Prepared fixture project unavailable.');
   const state=await controller.dispatch({type:'newTask',mode:'manual',request:'Work and Finance measurement'});
   if(state.error||!state.task?.id||state.activeProject?.root!==projectsDir)throw Error('Prepared fixture composer unavailable.');
   await witness();
  }
  if(fixture&&sourceBinding?.kind!=='guarded-code-source')await fixture.select(sourceBinding?'idle-code':benchmarkDefinition?'idle-code':fixtureWorkload);
  if(sourceBinding?.kind==='guarded-code-source'){
   await witness();const {createContinuationSourceOwner,createElectronContinuationSourceOwner}=await import('./continuation-source-owner.mjs');
   sourceOwner=(electronSource?createElectronContinuationSourceOwner:createContinuationSourceOwner)({binding:sourceBinding,fixture,controller,onFence:()=>historyBarrier.stop(),drainSource:()=>sourceDrain??=(async()=>{const historySettled=await historyBarrier.join();const historyClose=guardedHistoryEndpoint?await guardedHistoryEndpoint.drainSource():null;await fixture.close();const drained=sourceAdapter?{kind:'adapter',persistence:await sourceAdapter.close()}:{kind:'startup-controller',controllerClosed:true};if(!historySettled||historyClose?.status==='unknown')throw new HostError('unknown','History output remains unconfirmed.');return drained;})()});
  }
  if(sourceBinding&&['native','electron'].includes(sourceBinding.plan.target)&&sourceBinding.plan.kind==='interactive'&&sourceBinding.plan.profileId==='code-idle120'){
   await witness();idlePrepared=await fixture.prepareIdleHistory();await witness();
  }
  if(continuation){const {attachContinuationLifecycleHost}=await import('./continuation-lifecycle-host.mjs');continuationLifecycle=await attachContinuationLifecycleHost({fixtureRoot,dataDir,generation,fixture,controller,planFile:continuation.file,expectedPlanSha256:continuation.planSha256});}
  if(continuation){const {publishContinuationSourceReady}=await import('./continuation-host-binding.mjs');await publishContinuationSourceReady({binding:continuation,fixture,controller,dataDir,generation});}
  if(benchmarkDefinition){const {createFixtureBenchmarkCoordinator}=await import('./rust-fixture-benchmark.mjs');benchmark=await createFixtureBenchmarkCoordinator({definition:benchmarkDefinition,fixture,dataDir,generation,appPid});}
 }catch(error){
  if(!sourceRequest){await benchmark?.stop();if(fixture)await fixture.close();else if(controller)await controller.close();await benchmark?.close('unknown');await release();throw error;}
  try{if(sourceOwner){const result=await sourceOwner.close();if(result.status!=='confirmed'||result.operationJoin!=='settled')throw new HostError('unknown','Private source close remains unknown.');}else if(fixture)await fixture.close();else if(controller)await controller.close();await release();}catch(cleanup){throw new AggregateError([error,cleanup],'Private source startup cleanup remains unknown.');}throw error;
 }
 let idleSession,electronIdleSource;
 const stopSource=()=>{electronIdleSource?.stop();idleSession?.stop();historyBarrier?.stop();return sourceOwner?.stop();};
 const revalidateIdle=async()=>{
  await witness();
  if(closed||sourceDrain||sourceClose)throw new HostError('unavailable','Idle source closing.');
  const planFile=path.join(fixtureRoot,'continuation-measurement-plan-v3.json');await noLinks(planFile);
  const info=await lstat(planFile);
  if(!info.isFile()||info.nlink!==1||info.size>16384||createHash('sha256').update(await readFile(planFile)).digest('hex')!==sourceRequest.planFileSha256)throw new HostError('stale','Idle source plan changed.');
  fixture.observeIdleHistory();await witness();
  if(closed||sourceDrain||sourceClose)throw new HostError('unavailable','Idle source closing.');
  return fixture.observeIdleHistory();
 };
 const observeIdleCode=async()=>{
  const observation=await revalidateIdle();
  return{schemaVersion:1,scope:'source-backed-idle-code',sourceOwner:{...privateSourceIdentity,pid:process.pid},planSha256:sourceBinding.planSha256,phaseId:sourceRequest.phaseId,...observation,sourceObservationAtMs:performance.now()};
 };

 if(idlePrepared&&sourceBinding.plan.durationMs===120000){const {createIdleSourceSession}=await import('./idle-source-session.mjs');idleSession=createIdleSourceSession(observeIdleCode);}
 if(electronSource&&idleSession){const {createElectronIdleSource}=await import('./electron-idle-source.mjs');electronIdleSource=createElectronIdleSource({controller,observe:observeIdleCode,session:idleSession});}
 const closeSource=()=>sourceClose??=(async()=>{electronIdleSource?.stop();idleSession?.stop();historyBarrier?.stop();if(!sourceOwner){if(idlePrepared||workFinance){const settled=await historyBarrier.join(),historyClose=guardedHistoryEndpoint?await guardedHistoryEndpoint.drainSource():null;if(!settled||historyClose?.status==='unknown')throw new HostError('unknown','Idle history output remains unconfirmed.');}if(fixture)await fixture.close();else await controller.close();if(sourceAdapter)return await sourceAdapter.close();return;}const result=await sourceOwner.close(),state=sourceOwner.snapshot(),id=sourceBinding.coordinatorBinding;if(result.status!=='confirmed'||result.operationJoin!=='settled'||result.sourceOwner.id!==id.sourceOwnerId||result.sourceOwner.generation!==id.sourceGeneration||result.sourceOwner.pid!==process.pid||state.operationJoin!=='settled'||state.drainState!=='confirmed'||!state.hostDrain||state.hostDrain.record.operationId!==result.operationId)throw new HostError('unknown','Private source cleanup remains unknown.');return result;})();
 // The private source-owner receipt remains available through closeSource and
 // sourceSnapshot. The Code adapter exposes only its closed shutdown DTO after
 // that owner and its exact operation have been verified above.
 const result={controller,fixture,benchmark,prepareClose,ownerCapability:capability,...(sourceRequest?{sourceReady:sourceOwner?.ready??Promise.resolve(),sourceSnapshot:()=>sourceOwner?.snapshot()??(idlePrepared?fixture.observeIdleHistory():undefined),...(idlePrepared?{observeIdleCode}:{}),...(electronIdleSource?{electronIdleSource}:{}),stopSource,closeSource,createCodeAdapter(){if(sourceAdapter||sourceDrain||sourceClose||closed)throw Error('Private source adapter already bound or draining.');sourceAdapter=createRustCodeAdapter({controller,generation,capabilities:['code.fixture.v1']});return {...sourceAdapter,stopSource,async closeSource(){const receipt=await closeSource();return sourceOwner?{persistenceDrained:true,termination:'owner-must-confirm'}:receipt;},releaseOwner:()=>this.close()};}}:{}),close(){return closed??=(async()=>{await benchmark?.stop();try{try{await prepareClose();}finally{if(sourceRequest)await closeSource();else if(fixture)await fixture.close();else await controller.close();}}catch(error){await benchmark?.close('unknown');throw error;}await benchmark?.close('confirmed');if(historyBarrier&&!await historyBarrier.join())throw new HostError('unknown','History cleanup output remains unconfirmed.');await release();})();}};
 if(sourceRequest&&(sourceOwner||idlePrepared||workFinance)){const assertDrainOwner=()=>{if(closed||released)throw new HostError('unavailable','Guarded outer lease closing.');};const assertOwner=()=>{if(closed||sourceDrain||sourceClose||sourceOwner?.snapshot().closing)throw new HostError('unavailable','Guarded source closing.');};guardedFixtureSources.set(result,{controller,assertOwner,assertDrainOwner,revalidateDrain:async()=>{assertDrainOwner();await witness();assertDrainOwner();},barrier:historyBarrier,idleSource:idleSession,bootstrapIdentity:()=>({sourceOwnerId:sourceBinding.coordinatorBinding?.sourceOwnerId??privateSourceIdentity.id}),revalidate:async()=>{assertOwner();await witness();if(idlePrepared)await revalidateIdle();assertOwner();},attachEndpoint:endpoint=>{if(guardedHistoryEndpoint)throw new HostError('unavailable','History already bound.');guardedHistoryEndpoint=endpoint;},attachPublisher:(binder,hook)=>binder(sourceAdapter,hook)});}
 return result;
}

// Only a verified parent may remove a killed worker's record. Never infer cleanup from an absent response.
export async function releaseDeadFixtureHost({fixtureRoot,dataDir,ownerCapability,generation,workerPid}){
 ({dataDir}=await validateFixtureProfile({fixtureRoot,dataDir}));const parentFile=path.join(dataDir,PARENT_OWNER),ownerFile=path.join(dataDir,OWNER);await noLinks(parentFile);await noLinks(ownerFile);
 const parent=JSON.parse(await readFile(parentFile,'utf8')),record=JSON.parse(await readFile(ownerFile,'utf8'));
 if(parent.capability!==ownerCapability||parent.pid!==process.pid||parent.generation!==generation||record.generation!==generation||record.pid!==workerPid||parent.dataDir!==dataDir)throw Error('Cleanup ownership proof mismatch.');
 let alive=true;try{process.kill(workerPid,0);}catch(e){if(e.code==='ESRCH')alive=false;else throw e;}if(alive)throw Error('Worker is still alive; cleanup not confirmed.');await unlink(ownerFile);
}

export function createRustHost({adapter,codeAdapter,codePlatform,workAdapter,editorAdapter=workAdapter?.editorEndpoint,editorAbsent=false,settingsAdapter,retainedAdapter,schedulesAdapter,personalFactory,financeAdapter,financeFactory,nativeFiles,platformAdapter,bindPlatform,closeNativeListener,nativeSemantics=false,generation,input,output,onDisconnect=()=>{},onTransportFailure=()=>{},onInputStopped=()=>{}}){
 identifier(generation,'generation');
 if(!adapter&&!codeAdapter)throw Error('A fixture adapter is required.');
 const decoder=new FrameDecoder({wipeBodies:true}),inFlight=new Set(),seen=new Set(),queue=[],closePromises=new Map();
 const privateHistory=guardedHistoryAdapters.get(codeAdapter),historyPending=new Map();let historyEndpoint;
 let queuedBytes=0,writing=false,disconnected=false,negotiated=false,version=null,closing=null,nativeControl,platformBootstrap=false;
 let reverseCount=0,reverseBytes=0,requestBytes=0;
 const operations=new Set(),editorOperations=new Set(),editorOwners=new Map(),editorViews=new Map();let editorFenced=false,shutdownPending=false;
 let personalAdapter,personalOpening,personalOwner,personalRetired=false;
 const getPersonal=()=>personalAdapter?Promise.resolve(personalAdapter):personalOpening??=(async()=>{
  personalAdapter=await personalFactory?.({generation,namespace:personalOwner,send,onFatal:()=>disconnect('platform-or-personal'),budget:{
   tryAcquire(bytes){if(disconnected||!negotiated||version!==2||inFlight.size+reverseCount+financePermits.size>=MAX_IN_FLIGHT||requestBytes+reverseBytes+financePermits.size*8192+queuedBytes+bytes>MAX_QUEUE_BYTES)return false;reverseCount++;reverseBytes+=bytes;return true;},
   release(bytes){reverseCount--;reverseBytes-=bytes;}
  }});if(!personalAdapter)throw new HostError('unavailable','Personal unavailable.');return personalAdapter;
 })();
 const closePersonal=async()=>{if(personalOpening)await personalOpening.catch(()=>{});if(personalAdapter){const r=await personalAdapter.lifecycle.close();if(!r.confirmed||!r.persisted||r.dirty||r.unknown)throw new HostError('unknown','Personal close was not confirmed.');}};
 const financePermits=new Map();let financeOpening;
 const getFinance=()=>financeAdapter?Promise.resolve(financeAdapter):financeOpening??=(async()=>{const service=await financeFactory?.(financeKeys);if(!service)throw new HostError('unavailable','Finance unavailable.');financeAdapter=service;subscriptions.push(service.subscribe(event=>{if(negotiated&&version===2)send({protocol:2,generation,kind:'state.invalidated',domain:'finance',...event});}));return service;})();
 if(editorAbsent&&(editorAdapter||workAdapter))throw Error('Absent editor cannot be combined with a retained Work owner.');
 const fileEndpoint=nativeFiles?createNativeFileEndpoint({transfer:nativeFiles,generation,financeRevision:()=>financeAdapter?.fileRevision?.(),work:workAdapter,code:codePlatform}):null;
 const methods={'hello':'hello','snapshot.read':'snapshotRead','history.read':'historyRead','messageText.read':'messageTextRead','draft.save':'draftSave','state.ack':'stateAck','shutdown':'close'};
 const closeAdapter=service=>{if(!service)return Promise.resolve();if(!closePromises.has(service))closePromises.set(service,Promise.resolve().then(()=>service.close()));return closePromises.get(service);};
 const closeNative=async()=>{await closeNativeListener?.();await closeAdapter(nativeControl);};
 const closeFinance=async()=>{if(financeOpening)await financeOpening.catch(()=>{});await closeAdapter(financeAdapter);await financeKeys.drain();};
 const preflightEditor=async()=>{
  editorFenced=true;
  await Promise.allSettled([...editorOperations]);
  if(editorAdapter?.shutdownState().blocked)throw new HostError('unknown','Host shutdown is blocked by retained or incomplete editor drafts.');
  if(settingsAdapter?.shutdownState().blocked)throw new HostError('unknown','Host shutdown is blocked by unknown Settings source state.');
  if(schedulesAdapter?.shutdownState().blocked)throw new HostError('unknown','Host shutdown is blocked by unknown schedule state.');
  if(retainedAdapter?.shutdownState().blocked)throw new HostError('unknown','Host shutdown is blocked by unknown retained service state.');
 };
 const closeRetained=async()=>{if(retainedAdapter){const receipt=await closeAdapter(retainedAdapter);if(!receipt?.confirmed||receipt.unknown||!receipt.persisted||receipt.dirty||receipt.busy)throw new HostError('unknown','Retained service close was not confirmed.');}};
 const closeAll=async()=>{
  await preflightEditor();const errors=[];let receipt;
  // A file cleanup failure is sticky, but cannot abandon other live owners.
  for(const close of [()=>closeAdapter(fileEndpoint),closeRetained,()=>closeAdapter(schedulesAdapter),()=>closeAdapter(editorAdapter),()=>closeAdapter(settingsAdapter),async()=>{if(platformAdapter){const receipt=await closeAdapter(platformAdapter);if(!receipt?.confirmed||receipt.unknown||receipt.busy||!receipt.persisted)throw new HostError('unknown','Native platform source drain was not confirmed.');}},closePersonal,closeNative,closeFinance,()=>financeKeys.close(),()=>closeAdapter(workAdapter),()=>closeAdapter(adapter),async()=>{receipt=await (codeAdapter?.closeSource?codeAdapter.closeSource():closeAdapter(codeAdapter));}])try{await close();}catch(error){errors.push(error);}
  if(errors.length)throw new AggregateError(errors,'Source owner cleanup remains unconfirmed.');await codeAdapter?.releaseOwner?.();return receipt;
 };
 const stopInput=()=>{input.off('data',consume);input.pause();clearInterval(timer);for(const off of subscriptions)off();onInputStopped();};
 const disconnect=(reason=null)=>{
  if(disconnected)return;
  codeAdapter?.stopSource?.();disconnected=true;personalAdapter?.disconnect();decoder.dispose();financeKeys.close();
  for(const entry of queue){entry.completion?.(false);entry.settled?.();if(entry.secret)entry.bytes.fill(0);}
  queue.length=0;queuedBytes=0;stopInput();onDisconnect();void closeAll().catch(()=>{});
  if(reason)onTransportFailure(reason);
 };
 const pump=()=>{if(writing||disconnected||!queue.length)return;writing=true;const entry=queue[0],bytes=entry.bytes;try{output.write(bytes,error=>{writing=false;if(disconnected)return;queue.shift();queuedBytes-=bytes.length;entry.settled?.();entry.completion?.(!error);if(entry.secret)bytes.fill(0);if(error)disconnect('output-write');else pump();});}catch{writing=false;disconnect('output-write');}};
 const send=(value,settled,completion)=>{let finished=false;const complete=ok=>{if(!finished){finished=true;completion?.(ok);}};if(disconnected){complete(false);return false;}const secret=value.kind==='finance.protection.request'||value.kind==='editor.native.response'&&value.method==='register';let frame;try{frame=secret?encodeSensitiveFrame(value):encodeFrame(value);}catch{complete(false);disconnect('response-encoding');return false;}if(queuedBytes+requestBytes+reverseBytes+financePermits.size*8192+frame.length>MAX_QUEUE_BYTES){if(secret)frame.fill(0);complete(false);disconnect('output-budget');return false;}queue.push({bytes:frame,settled,secret,completion:complete});queuedBytes+=frame.length;pump();return !disconnected;};
 bindPlatform?.({generation,send,onFatal:()=>disconnect('platform-or-personal'),budget:{tryAcquirePair(first,second){const bytes=first+second;if(!Number.isSafeInteger(bytes)||first<0||second<0||disconnected||!negotiated&&!platformBootstrap||version!==2||inFlight.size+reverseCount+financePermits.size+2>MAX_IN_FLIGHT||requestBytes+reverseBytes+financePermits.size*8192+queuedBytes+bytes>MAX_QUEUE_BYTES)return false;reverseCount+=2;reverseBytes+=bytes;return true;},tryAcquire(bytes){if(disconnected||!negotiated&&!platformBootstrap||version!==2||inFlight.size+reverseCount+financePermits.size>=MAX_IN_FLIGHT||requestBytes+reverseBytes+financePermits.size*8192+queuedBytes+bytes>MAX_QUEUE_BYTES)return false;reverseCount++;reverseBytes+=bytes;return true;},release(bytes){reverseCount--;reverseBytes-=bytes;}}});
 const financeKeys=createFinanceKeyTransport({generation,send,onFatal:()=>disconnect('finance-protection'),budget:{tryAcquire(bytes,parent){const permit=financePermits.get(parent);if(disconnected||!permit||permit.busy||bytes>8192)return false;permit.busy=true;return true;},release(_bytes,parent){const permit=financePermits.get(parent);if(permit)permit.busy=false;}}});
 if(nativeSemantics)nativeControl=createNativeSemanticTransport({generation,send,onFatal:(_error,stage)=>disconnect(stage),budget:{tryAcquire(bytes){if(disconnected||closing||!negotiated||version!==2||inFlight.size+reverseCount+financePermits.size>=MAX_IN_FLIGHT||requestBytes+reverseBytes+financePermits.size*8192+queuedBytes+bytes>MAX_QUEUE_BYTES)return false;reverseCount++;reverseBytes+=bytes;return true;},release(bytes){reverseCount--;reverseBytes-=bytes;}}});
 // Controlled fixture bridge. Exact output completion is independent of the
 // existing legacy settlement callback and does not prove native receipt.
 if(privateHistory){
  const {source,endpointFactory,publisherBinder}=privateHistory;let currentCodeRevision=()=>{throw new HostError('unavailable','Publisher unavailable.');};
  historyEndpoint=endpointFactory({controller:source.controller,generation,idleSource:source.idleSource,owner:{check:source.assertOwner,acquire(){source.assertOwner();return source.barrier.acquire();},assert(token){source.assertOwner();source.barrier.assert(token);},release:(token,ok)=>source.barrier.release(token,ok),revalidate:source.revalidate,assertDrain(token){source.assertDrainOwner();source.barrier.assertDrain(token);},revalidateDrain:source.revalidateDrain},codeRevision:()=>currentCodeRevision(),canSendEvent:()=>!disconnected&&!closing&&negotiated&&version===2&&inFlight.size+reverseCount+financePermits.size<MAX_IN_FLIGHT&&requestBytes+reverseBytes+financePermits.size*8192+queuedBytes+1048580<=MAX_QUEUE_BYTES,send(frame,settle){
   if(frame.kind==='history.native.invalidated'){if(disconnected||closing||!negotiated||version!==2||inFlight.size+reverseCount+financePermits.size>=MAX_IN_FLIGHT){settle(false);return false;}reverseCount++;let released=false;const done=()=>{if(!released){released=true;reverseCount--;}};const accepted=send(frame,done,settle);if(!accepted)done();return accepted;}
   const entry=historyPending.get(frame.requestId);if(!entry){settle(false);return false;}const {done,release}=entry;
   const accepted=send(frame,()=>{historyPending.delete(frame.requestId);done();},ok=>{try{settle(ok);}finally{release(ok);}});
   if(!accepted){historyPending.delete(frame.requestId);done();}return accepted;
  }});
  source.attachEndpoint(historyEndpoint);currentCodeRevision=source.attachPublisher(publisherBinder,cause=>historyEndpoint.publishCause(cause));
 }
 // Preserve the private history protocol even when admission fails before the
 // endpoint runs (for example, shutdown races an already queued observation).
 const rejectHistory=request=>{
  if(request.protocol!==2||request.generation!==generation||request.contract!=='native-code-history-v1'||request.endpointVersion!==1||request.domain!=='code-history'||!['bind','observe','readPage','readBody','idleStart','idleObserve','idleEnd','ack','close'].includes(request.method)||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||(request.method!=='bind'&&(typeof request.leaseId!=='string'||!request.leaseId.length||request.leaseId.length>200))){disconnect();return;}
  send({protocol:2,generation,contract:'native-code-history-v1',endpointVersion:1,kind:'history.native.response',domain:'code-history',requestId:request.requestId,method:request.method,...(request.method==='bind'?{}:{leaseId:request.leaseId}),error:{code:'unavailable',message:'History fixture request rejected.'}});
 };
 const reply=(request,value,settled)=>send({protocol:version??(request.protocol===2&&codeAdapter?2:PROTOCOL),generation,requestId:typeof request.requestId==='string'?request.requestId:'invalid',kind:request.kind==='file.native.request'?'file.native.response':request.kind==='domain.request'?'domain.response':request.kind==='finance.native.request'?'finance.native.response':request.kind==='editor.native.request'?'editor.native.response':request.kind==='settings.native.request'?'settings.native.response':request.kind==='personal.native.request'?'personal.native.response':request.kind==='retained.native.request'?'retained.native.response':request.kind==='schedules.native.request'?'schedules.native.response':'response',...(['file.native.request','domain.request','finance.native.request','editor.native.request','settings.native.request','personal.native.request','retained.native.request','schedules.native.request'].includes(request.kind)?{domain:request.domain}:{}),...((version===2||request.protocol===2)?{method:request.method}:{}),...value},settled);
 const subscriptions=[];
 if(adapter)subscriptions.push(adapter.subscribe(event=>{if(negotiated&&version===1)send({protocol:1,generation,kind:'state.invalidated',...event});}));
 if(codeAdapter)subscriptions.push(codeAdapter.subscribe(event=>{if(negotiated&&version===2)send({protocol:2,generation,kind:'state.invalidated',domain:'code',...event});}));
 if(financeAdapter)subscriptions.push(financeAdapter.subscribe(event=>{if(negotiated&&version===2)send({protocol:2,generation,kind:'state.invalidated',domain:'finance',...event});}));
 if(workAdapter)subscriptions.push(workAdapter.subscribe(event=>{if(negotiated&&version===2)send({protocol:2,generation,kind:'state.invalidated',domain:'work',...event});}));
 const timer=setInterval(()=>{if(version===1)adapter?.checkAckDeadline?.();else if(version===2){codeAdapter?.checkAckDeadline?.();historyEndpoint?.checkAckDeadline?.();}},100);timer.unref();
 function consume(chunk){let requests;try{requests=decoder.push(chunk);}catch{disconnect('input-decoding');return;}finally{if(Buffer.isBuffer(chunk))chunk.fill(0);}for(const request of requests){
  if(disconnected)break;
  if(['tools.store.response','background.native.response','background.native.event'].includes(request.kind)){if(!platformAdapter||!negotiated&&!platformBootstrap||version!==2||!platformAdapter.accept(request))disconnect('platform-or-personal');continue;}
  if(['personal.view.response','personal.view.event'].includes(request.kind)){if(!negotiated||version!==2||!personalAdapter||!personalAdapter.accept(request))disconnect('platform-or-personal');continue;}
  if(request.kind==='finance.protection.response'){if(!negotiated||version!==2||!financeKeys.accept(request))disconnect('finance-protection');continue;}
  if(request.kind==='semantic.state'||request.kind==='semantic.response'){
   if(!nativeControl||!negotiated||version!==2||!nativeControl.accept(request))disconnect('native-semantic');
   continue;
  }
  let reservedBytes;
  try{
   if(request.kind==='file.native.request'&&fileEndpoint)validateNativeFileEnvelope(request,generation);
   else if(request.kind==='editor.native.request'&&editorAbsent){
    validateEditorEnvelope(request,generation);
    if(request.method!=='shutdownState')throw new HostError('unavailable','Editor is not present on this source.');
   }
   else if(request.kind==='editor.native.request'&&editorAdapter){
    validateEditorEnvelope(request,generation);
    const channel=request.requestId.split('-')[1],owner=editorOwners.get(channel),viewId=request.params.viewId??request.params.source?.viewId;
    if(request.method==='register'){
     if(owner&&owner!==viewId||editorViews.has(viewId)&&editorViews.get(viewId)!==channel||!owner&&editorOwners.size>=4096)throw new HostError('denied','Native editor channel belongs to another view.');
    }else if(request.method!=='shutdownState'&&owner!==viewId)throw new HostError('denied','Native editor channel does not own this view.');
   }
   else if(request.kind==='personal.native.request'&&personalFactory){
    validatePersonalEnvelope(request,generation);
    const owner=request.requestId.split('-')[1];
    if(personalOwner&&personalOwner!==owner&&(!personalRetired||request.method!=='fixture'))throw new HostError('denied','Personal owner is retained.');
    if(personalOwner!==owner&&request.method!=='fixture')throw new HostError('denied','Personal fixture must bind first.');
   }
   else if(request.kind==='settings.native.request'&&settingsAdapter)validateSettingsEnvelope(request,generation);
   else if(request.kind==='schedules.native.request'&&schedulesAdapter)validateSchedulesEnvelope(request,generation);
   else if(request.kind==='retained.native.request'&&retainedAdapter)validateRetainedEnvelope(request,generation);
   else if(request.kind==='domain.request'&&request.domain==='finance'&&(financeAdapter||financeFactory))validateFinanceEnvelope(request,generation);
   else if(request.kind==='finance.native.request'&&(financeAdapter||financeFactory))validateFinanceNativeEnvelope(request,generation);
   else if(request.kind==='domain.request'&&workAdapter)validateWorkEnvelope(request,generation);
   else if(request.kind==='history.native.request'&&historyEndpoint){if(request.protocol!==2||request.generation!==generation||request.domain!=='code-history'||!['bind','observe','readPage','readBody','idleStart','idleObserve','idleEnd','ack','close'].includes(request.method)||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200)throw new HostError('rejected','History fixture request unavailable.');}
   else if(request.protocol===1&&adapter)validateRequest(request,generation);
   else if(request.protocol===2&&codeAdapter)validateCodeRequest(request,generation);
   else throw new HostError('rejected','Protocol is unavailable.');
   if(version!==null&&version!==request.protocol)throw new HostError('rejected','The connection protocol is already selected.');
   if(closing)throw new HostError('rejected','Host is closing.');
   if(request.domain==='editor'&&editorFenced)throw new HostError('rejected','Editor admission is fenced for shutdown preflight.');
   if(['settings','retained','schedules'].includes(request.domain)&&shutdownPending)throw new HostError('rejected','Settings admission is fenced for shutdown preflight.');
   if(request.domain==='file'&&shutdownPending)throw new HostError('rejected','Native file admission is fenced for shutdown preflight.');
   if(request.method==='shutdown'&&shutdownPending)throw new HostError('rejected','Shutdown preflight is pending.');
   if(seen.has(request.requestId))throw new HostError('rejected','Duplicate request ID.');
   if(seen.size>=100000)throw new HostError('rejected','Request identity budget exhausted; relaunch host.');
   if(inFlight.size+reverseCount+financePermits.size+(request.domain==='finance'&&request.method!=='revokeOwner'?1:0)>=MAX_IN_FLIGHT)throw new HostError('rejected','32-request in-flight limit exceeded.');
   reservedBytes=encodeFrame(request).length;
   if(requestBytes+reverseBytes+financePermits.size*8192+queuedBytes+reservedBytes+(request.domain==='finance'&&request.method!=='revokeOwner'?8192:0)>MAX_QUEUE_BYTES)throw new HostError('rejected','Request queue byte budget exceeded.');
   if(!negotiated&&request.method!=='hello')throw new HostError('rejected','Hello negotiation required.');
  }catch(error){if(request.kind==='history.native.request'){rejectHistory(request);continue;}reply(request,{error:request.domain==='finance'?financeHostError(error):request.domain==='editor'?editorHostError(error):request.domain==='settings'?settingsHostError(error):request.domain==='schedules'?schedulesHostError(error):request.domain==='retained'?retainedHostError(error):{code:'rejected',message:error.message}});continue;}
  let historyToken,historyReleased=false;
  const releaseHistory=ok=>{if(historyToken&&!historyReleased){historyReleased=true;privateHistory.source.barrier.release(historyToken,ok);}};
  if(request.kind==='history.native.request'){
   try{if(request.method==='ack'||request.method==='close'){privateHistory.source.assertDrainOwner();historyToken=privateHistory.source.barrier.acquireDrain();}else{privateHistory.source.assertOwner();historyToken=privateHistory.source.barrier.acquire();}}
   catch{rejectHistory(request);continue;}
  }
  // Pin at admission, before asynchronous hello completion can race another version.
  version??=request.protocol;seen.add(request.requestId);inFlight.add(request.requestId);requestBytes+=reservedBytes;
  if(request.kind==='personal.native.request'&&personalOwner!==request.requestId.split('-')[1]){personalOwner=request.requestId.split('-')[1];personalAdapter=undefined;personalOpening=undefined;personalRetired=false;}
  if(request.kind==='editor.native.request'&&request.method==='register'){const channel=request.requestId.split('-')[1];editorOwners.set(channel,request.params.viewId);editorViews.set(request.params.viewId,channel);}
  if(request.domain==='finance'&&request.method!=='revokeOwner')financePermits.set(request.requestId,{busy:false});
  let wireDone;const wireSettled=new Promise(resolve=>{wireDone=resolve;});
  let released=false;const settled=()=>{if(released)return;released=true;inFlight.delete(request.requestId);requestBytes-=reservedBytes;wireDone();};
  let responded=false;const respond=value=>{responded=true;return reply(request,value,settled);};
  let finishClosing,operation;
  if(request.method==='shutdown'){shutdownPending=true;editorFenced=true;if(version===1)closing=new Promise(resolve=>{finishClosing=resolve;});}
  operation=Promise.resolve().then(async()=>{try{
   if(request.kind==='history.native.request'&&historyEndpoint){
    historyPending.set(request.requestId,{done:settled,release:releaseHistory});responded=true;try{await historyEndpoint.request(request,historyToken);}catch(error){
     historyPending.delete(request.requestId);const code=['invalid','unavailable','pending','stale','unknown','capacity','closing'].includes(error?.code)?error.code:'unavailable';
     const reason=error?.reason;const safeCode=(code==='pending'&&reason!=='history-transaction-unsettled'||code==='unknown'&&!['external-database-change','write-outcome-unknown','revision-exhausted'].includes(reason))?'unavailable':code;
     send({protocol:2,generation,contract:'native-code-history-v1',endpointVersion:1,kind:'history.native.response',domain:'code-history',requestId:request.requestId,method:request.method,...(request.method==='bind'?{}:{leaseId:request.leaseId}),error:{code:safeCode,message:'History fixture request rejected.',...(['pending','unknown'].includes(safeCode)?{reason}:{})}},settled,releaseHistory);
    }
   }else if(request.kind==='file.native.request'){
    try{respond({result:await fileEndpoint.request(request)});}catch(error){respond({error:{code:['unknown','denied','stale','unavailable','busy'].includes(error.code)?error.code:'rejected',message:'Native file operation unavailable or rejected.'}});}
   }else if(request.kind==='editor.native.request'){
    try{respond({result:editorAbsent?{blocked:false}:await editorAdapter.request(request)});}catch(error){respond({error:editorHostError(error)});}
   }else if(request.kind==='personal.native.request'){
    try{const result=await (await getPersonal()).request(request);if(request.method==='close')personalRetired=result.confirmed===true&&result.persisted===true&&result.dirty===false&&result.unknown===false;respond({result});}catch(error){respond({error:{code:['unknown','denied','stale','unavailable','busy'].includes(error.code)?error.code:'unknown'}});}
   }else if(request.kind==='schedules.native.request'){
    try{respond({result:await schedulesAdapter.request(request)});}catch(error){respond({error:schedulesHostError(error)});}
   }else if(request.kind==='retained.native.request'){
    try{respond({result:await retainedAdapter.request(request)});}catch(error){respond({error:retainedHostError(error)});}
   }else if(request.kind==='settings.native.request'){
    try{respond({result:await settingsAdapter.request(request)});}catch(error){respond({error:settingsHostError(error)});}
   }else if(request.domain==='finance'&&['domain.request','finance.native.request'].includes(request.kind)){
    try{respond({result:await financeKeys.run(request.requestId,async()=>{const service=await getFinance();return request.kind==='finance.native.request'?service.native(request):service.request(request);})});}catch(error){respond({error:financeHostError(error)});}
   }else if(request.kind==='domain.request'){
    try{respond({result:await workAdapter.request(request)});}catch(error){respond({error:workHostError(error)});}
   }else if(version===2){
    const response=request.method==='shutdown'?{protocol:2,generation,kind:'response',requestId:request.requestId,method:request.method,result:null}:await codeAdapter.request(request);
    if(!response||response.protocol!==2||response.generation!==generation||response.kind!=='response'||response.requestId!==request.requestId||response.method!==request.method||Object.hasOwn(response,'result')===Object.hasOwn(response,'error')){disconnect('response-identity');return;}
    if(request.method==='shutdown'&&!response.error){
     try{await preflightEditor();}catch(error){editorFenced=false;shutdownPending=false;throw error;}
     closing=new Promise(resolve=>{finishClosing=resolve;});
     codeAdapter?.stopSource?.();
     await Promise.allSettled([...operations].filter(p=>p!==operation));
     response.result=await closeAll();
    }
    if(request.method==='hello'&&!response.error){if(platformAdapter){platformBootstrap=true;try{await platformAdapter.initialize(request);}finally{platformBootstrap=false;}}negotiated=true;}
    responded=true;send(response,settled);
   }else{
    const result=request.method==='shutdown'?await closeAdapter(adapter):await adapter[methods[request.method]](request.params);
    if(request.method==='hello')negotiated=true;
    respond({result});
   }
   if(request.method==='shutdown')stopInput();
  }catch(error){
   // Protocol-2 Code shutdown has a finite CodeErrorCode vocabulary. A
   // failed preflight or source drain cannot prove clean ownership, so keep
   // it unknown instead of emitting the legacy-only `rejected` code.
   const code=version===2&&request.kind==='request'&&request.method==='shutdown'?'unknown':error instanceof HostError?error.code:'rejected';
   respond({error:{code,message:error instanceof HostError?error.message:'Fixture operation rejected.'}});
  }
  finally{financePermits.delete(request.requestId);if(!responded||disconnected){settled();releaseHistory(false);}finishClosing?.();operations.delete(operation);}});
  operations.add(operation);if(request.kind==='editor.native.request'){const drain=Promise.allSettled([operation,wireSettled]).then(()=>editorOperations.delete(drain));editorOperations.add(drain);}
 }}
 input.on('data',consume);input.on('end',()=>{try{decoder.finish();}catch{disconnect('input-decoding');return;}disconnect(closing?null:'input-ended');});input.on('error',()=>disconnect('input-ended'));output.on('error',()=>disconnect('output-write'));
 return{nativeControl,get disconnected(){return disconnected;},get queuedBytes(){return queuedBytes;},async close(){if(closing)await closing;try{await preflightEditor();}catch(error){if(!closing&&!disconnected){editorFenced=false;shutdownPending=false;}throw error;}let finish;closing=new Promise(resolve=>{finish=resolve;});codeAdapter?.stopSource?.();try{await Promise.allSettled([...operations]);await closeAll();disconnect();}finally{finish();}}};
}

// Compose the original guarded source with the fixed history endpoint and,
// for native measurement only, the actual Work/editor and semantic owners.
async function createGuardedHistoryHost({sourceHandle,generation,input,output,endpointFactory,publisherBinder,nativeSemantics=false,closeNativeListener,workAdapter,financeFactory,onTransportFailure,onInputStopped}){
 await sourceHandle.sourceReady;
 const source=guardedFixtureSources.get(sourceHandle);
 if(!source||typeof endpointFactory!=='function'||typeof publisherBinder!=='function')throw new HostError('unavailable','Guarded fixture source unavailable.');
 source.assertOwner();const codeAdapter=sourceHandle.createCodeAdapter();
 guardedHistoryAdapters.set(codeAdapter,{source,endpointFactory,publisherBinder});
 return createRustHost({codeAdapter,workAdapter,editorAbsent:!workAdapter,financeFactory,generation,input,output,nativeSemantics,closeNativeListener,onTransportFailure,onInputStopped});
}
async function openNativeFixtureControl(dataDir,controller,transport,{measurementFixture=false,workspaceInputPlan}={}){
 const [{createNativeControlAdapter},{createNativeControlHost}]=await Promise.all([
  import('./native-control-adapter.mjs'),import('../../electron/native-control-host.mjs'),
 ]);
 const service=createNativeControlAdapter({
  lifecycle:transport.lifecycle,semanticClient:transport.semanticClient,measurementFixture,workspaceInputPlan,
  readChat:args=>controller.readChatHistory(args),
  status(){
   const state=controller.getState(),tasks=state.tasks??[];
   return {version:'native-fixture',platform:process.platform,arch:process.arch,packaged:false,busy:!!state.busy,selectedTaskId:state.task?.id??null,
    runtime:{status:state.runtime?.status??'unavailable',hostVersion:state.runtime?.hostVersion??null,liveVerified:false,needsAttention:!!state.runtime?.pending},
    personal:{destination:'unavailable',loading:false,visible:false,authenticating:false,hasError:false,available:false},
    chats:tasks.slice(0,100).map(task=>({id:task.id,title:task.title,projectId:task.projectId,status:task.runtimeStatus??'idle',archived:!!task.archived})),chatsTruncated:tasks.length>100};
  },
 });
 let host;
 try{host=await createNativeControlHost({dataDir,service});await host.command({type:'enable'});}
 catch(error){await host?.close();await service.close();throw error;}
 return {async close(){await host.close();await service.close();}};
}

// The private bootstrap has a separate, bounded reader and never hands early bytes to the normal host.
function parsePrivateJson(bytes){
 const text=new TextDecoder('utf-8',{fatal:true}).decode(bytes);let at=0;
 const ws=()=>{while(/[\x20\t\r\n]/.test(text[at]??'')&&at<text.length)at++;};
 function str(){const start=at++;while(at<text.length){const ch=text[at++];if(ch==='\\'){if(at>=text.length)throw Error('Invalid private JSON');at++;}else if(ch==='"')return JSON.parse(text.slice(start,at));}throw Error('Invalid private JSON');}
 function value(depth){if(depth>64)throw Error('Private JSON depth');ws();const ch=text[at];
  if(ch==='"'){str();return;}
  if(ch==='{'){at++;ws();const seen=new Set();if(text[at]==='}'){at++;return;}for(;;){ws();if(text[at]!=='"')throw Error('Private JSON key');const key=str();if(seen.has(key))throw Error('Duplicate private JSON key');seen.add(key);ws();if(text[at++]!==':')throw Error('Private JSON colon');value(depth+1);ws();const next=text[at++];if(next==='}')return;if(next!==',')throw Error('Private JSON object');}}
  if(ch==='['){at++;ws();if(text[at]===']'){at++;return;}for(;;){value(depth+1);ws();const next=text[at++];if(next===']')return;if(next!==',')throw Error('Private JSON array');}}
  const m=/^(?:true|false|null|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?)/.exec(text.slice(at));if(!m)throw Error('Private JSON value');at+=m[0].length;
 }
 value(0);ws();if(at!==text.length)throw Error('Private JSON trailing bytes');return JSON.parse(text);
}
function privateBootstrapReader(input,deadline){
 let buf=Buffer.alloc(0),pending=null,failed=null,accepting=false;
 const fail=()=>{failed??=Error('Private bootstrap rejected');buf.fill(0);buf=Buffer.alloc(0);if(pending){const p=pending;pending=null;clearTimeout(p.timer);p.reject(failed);}};
 const onData=chunk=>{if(!accepting||!pending){chunk.fill(0);fail();return;}const merged=Buffer.concat([buf,chunk]);buf.fill(0);chunk.fill(0);buf=merged;if(buf.length>pending.max+4){fail();return;}if(buf.length<4)return;const size=buf.readUInt32LE();if(!size||size>pending.max){fail();return;}if(buf.length<4+size)return;if(buf.length!==4+size){fail();return;}const p=pending;pending=null;accepting=false;clearTimeout(p.timer);try{const value=parsePrivateJson(buf.subarray(4));buf.fill(0);buf=Buffer.alloc(0);p.resolve(value);}catch{fail();p.reject(Error('Private bootstrap rejected'));}};
 const onEnd=()=>fail();input.on('data',onData);input.on('end',onEnd);input.on('error',onEnd);
 return{next(max){if(failed||pending||performance.now()>=deadline)return Promise.reject(Error('Private bootstrap rejected'));accepting=true;return new Promise((resolve,reject)=>{const timer=setTimeout(fail,Math.max(1,deadline-performance.now()));pending={max,resolve,reject,timer};});},check(){if(failed||pending||buf.length)throw Error('Private bootstrap rejected');},dispose(){input.off('data',onData);input.off('end',onEnd);input.off('error',onEnd);buf.fill(0);buf=Buffer.alloc(0);}};
}
function exactPrivate(value,keys){return value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).length===keys.length&&keys.every(k=>Object.hasOwn(value,k));}
const preparedTransportExit=Object.freeze({
 'output-write':41,
 'response-encoding':42,
 'output-budget':43,
 'platform-or-personal':44,
 'finance-protection':45,
 'native-semantic':46,
 'input-decoding':47,
 'response-identity':48,
 'input-ended':49,
 'semantic-envelope':50,
 'semantic-state':51,
 'semantic-reply-owner':52,
 'semantic-result':53,
 'semantic-error-code':54,
});
const privateDeadlineError=()=>Object.assign(Error('Private bootstrap deadline'),{code:'measurement-deadline'});
async function sendPrivate(value,deadline,onWritten=()=>{}){if(performance.now()>=deadline)throw privateDeadlineError();const bytes=encodeSensitiveFrame(value);if(bytes.length-4>1024){bytes.fill(0);throw Error('Private frame too large');}await new Promise((resolve,reject)=>{let done=false;const timer=setTimeout(()=>{if(done)return;done=true;process.stdout.destroy();reject(Error('Private bootstrap deadline'));},Math.max(1,deadline-performance.now()));timer.unref();try{process.stdout.write(bytes,error=>{bytes.fill(0);if(done)return;done=true;clearTimeout(timer);if(error)reject(error);else if(performance.now()>=deadline)reject(privateDeadlineError());else{try{onWritten();resolve();}catch(failure){reject(failure);}}});}catch(error){bytes.fill(0);if(!done){done=true;clearTimeout(timer);reject(error);}}});}
async function withinPrivateDeadline(promise,deadline){if(performance.now()>=deadline)throw privateDeadlineError();let timer;try{const value=await Promise.race([promise,new Promise((_,reject)=>{timer=setTimeout(()=>reject(privateDeadlineError()),Math.max(1,deadline-performance.now()));timer.unref();})]);if(performance.now()>=deadline)throw privateDeadlineError();return value;}finally{clearTimeout(timer);}}
async function launchMeasurementFixture(options,deadline){
 fixtureStartupStage='measurement-bootstrap';const lifetimeGuard=setInterval(()=>{},1000),reader=privateBootstrapReader(process.stdin,deadline);let handle,host,workAdapter,controlResolve,controlSettled=false;
 const controlReady=new Promise(resolve=>{controlResolve=value=>{if(!controlSettled){controlSettled=true;resolve(value);}};});
 let listenerClosing;const closeNativeListener=()=>listenerClosing??=(async()=>{const control=await controlReady;await control?.close();})();
 const text=v=>typeof v==='string'&&v.length>0&&Buffer.byteLength(v)<=160&&!/[\x00-\x1f\x7f]/.test(v);
 try{
  const b=await reader.next(24576);const fields=['kind','version','nonce','planBase64','planSha256','phaseId','applicationOwner'];
  if(!exactPrivate(b,fields)||b.kind!=='measurement.bootstrap'||b.version!==1||typeof b.nonce!=='string'||!/^[A-Za-z0-9_-]{43}$/.test(b.nonce)||Buffer.from(b.nonce,'base64url').length!==32||Buffer.from(b.nonce,'base64url').toString('base64url')!==b.nonce||typeof b.planBase64!=='string'||!/^([A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(b.planBase64)||!/^[a-f0-9]{64}$/.test(b.planSha256)||!text(b.phaseId))throw Error('Private bootstrap rejected');
  const planBytes=Buffer.from(b.planBase64,'base64');try{if(!planBytes.length||planBytes.length>16384||planBytes.toString('base64')!==b.planBase64||createHash('sha256').update(planBytes).digest('hex')!==b.planSha256)throw Error('Private plan invalid');var plan=parsePrivateJson(planBytes);validateMeasurementRunPlan(plan);}finally{planBytes.fill(0);}
  const parent=JSON.parse(await withinPrivateDeadline(readFile(path.join(options['--data-dir'],PARENT_OWNER),'utf8'),deadline));if(!process.env.MUSEBENCH_RUST_OWNER_CAPABILITY||b.applicationOwner?.pid!==parent.pid||parent.capability!==process.env.MUSEBENCH_RUST_OWNER_CAPABILITY)throw Error('Private parent invalid');
  const workFinance=plan.target==='native' && plan.kind==='interactive' && plan.profileId==='work-finance-active120';
  const opening=openFixtureController({fixtureRoot:options['--fixture-root'],dataDir:options['--data-dir'],generation:options['--generation'],ownerCapability:process.env.MUSEBENCH_RUST_OWNER_CAPABILITY,fixturePlan:workFinance?undefined:'code-history-streams-v1',fixtureWorkload:'loaded-history',measurementSource:{plan,planFileSha256:b.planSha256,phaseId:b.phaseId,applicationOwner:b.applicationOwner}});
  try{handle=await withinPrivateDeadline(opening,deadline);}catch(error){if(error?.code!=='measurement-deadline')throw error;try{const lateOwner=await opening;await lateOwner.close();}catch(cleanup){throw new AggregateError([error,cleanup],'Private bootstrap opening cleanup unknown');}throw error;}
  await withinPrivateDeadline(handle.sourceReady,deadline);reader.check();const source=guardedFixtureSources.get(handle);if(!source)throw Error('Private source unavailable');await withinPrivateDeadline(source.revalidate(),deadline);reader.check();
  const identity=source.bootstrapIdentity();const common={version:1,nonce:b.nonce,planSha256:b.planSha256,phaseId:b.phaseId,sourceGeneration:options['--generation'],childPid:process.pid,sourceOwnerId:identity.sourceOwnerId};
  let commit;await sendPrivate({kind:'measurement.ready',...common},deadline,()=>{commit=reader.next(1024);});const c=await commit;
  const expected={kind:'measurement.commit',...common};if(!exactPrivate(c,Object.keys(expected))||Object.keys(expected).some(k=>c[k]!==expected[k]))throw Error('Private commit mismatch');
  await withinPrivateDeadline(source.revalidate(),deadline);reader.check();if(performance.now()>=deadline)throw Error('Private bootstrap deadline');
  const [{createPrivateHistoryRevisionEndpoint},{bindGuardedCodePublisher}]=await withinPrivateDeadline(Promise.all([import('./history-revision-endpoint.mjs'),import('./rust-code-adapter.mjs')]),deadline);
  const idle=plan.target==='native'&&plan.kind==='interactive'&&plan.profileId==='code-idle120'&&plan.durationMs===120000;
  if(!idle){
   const workOpening=openFixtureWork({fixtureRoot:options['--fixture-root'],dataDir:options['--data-dir'],generation:options['--generation']});
   try{workAdapter=await withinPrivateDeadline(workOpening,deadline);}catch(error){
    if(error?.code==='measurement-deadline'){try{const late=await workOpening;await late.close();}catch(cleanup){throw new AggregateError([error,cleanup],'Private Work opening cleanup unknown');}}
    throw error;
   }
  }
  const financeFactory=workFinance?async keys=>{
   const dir=path.join(options['--data-dir'],'finance');
   await noLinks(dir);
   return openFixtureFinance({dir,generation:options['--generation'],keys});
  }:undefined;
  const routed=new PassThrough();const hostOpening=createGuardedHistoryHost({sourceHandle:handle,generation:options['--generation'],input:routed,output:process.stdout,endpointFactory:createPrivateHistoryRevisionEndpoint,publisherBinder:bindGuardedCodePublisher,nativeSemantics:true,closeNativeListener,workAdapter,financeFactory,
   // The supervisor retains only exit status and the stderr byte count. Classify
   // a failed prepared-workload connection without exposing its frame contents.
   onTransportFailure:workFinance?reason=>{process.exitCode=preparedTransportExit[reason];}:undefined,onInputStopped:()=>{process.stdin.unpipe(routed);process.stdin.pause();process.stdin.destroy();}});
  try{host=await withinPrivateDeadline(hostOpening,deadline);}catch(error){if(error?.code!=='measurement-deadline')throw error;controlResolve(null);try{const lateHost=await hostOpening;await lateHost.close();}catch(cleanup){throw new AggregateError([error,cleanup],'Private bootstrap host cleanup unknown');}throw error;}
  const listenerOpening=openNativeFixtureControl(options['--data-dir'],handle.controller,host.nativeControl,{measurementFixture:true,workspaceInputPlan:workFinance?plan:undefined});
  try{controlResolve(await withinPrivateDeadline(listenerOpening,deadline));}catch(error){
   if(error?.code==='measurement-deadline'){try{const late=await listenerOpening;controlResolve(late);}catch{controlResolve(null);}}
   else controlResolve(null);
   throw error;
  }
  reader.check();await sendPrivate({kind:'measurement.active',...common},deadline,()=>{reader.check();reader.dispose();process.stdin.pipe(routed);process.stdin.once('end',()=>{void host.close().catch(()=>{process.exitCode=1;});});});
 }catch(error){controlResolve(null);reader.dispose();process.stdin.destroy();if(handle){const failures=[];if(host)try{await host.close();}catch(cleanup){failures.push(cleanup);}else if(workAdapter)try{await workAdapter.close();}catch(cleanup){failures.push(cleanup);}try{await handle.close();}catch(cleanup){failures.push(cleanup);}if(failures.length)throw new AggregateError([error,...failures],'Private bootstrap cleanup unknown');}throw error;}finally{clearInterval(lifetimeGuard);}
}

let fixtureStartupStage='arguments';
async function main(){
 const privateDeadline=performance.now()+60000;const args=process.argv.slice(2),allowed=new Set(['--fixture-root','--data-dir','--generation','--fixture-plan','--fixture-workload','--benchmark-plan','--protocol','--native-control','--code-runtime-fixture','--finance-preparation','--code-readback','--continuation-plan','--continuation-plan-sha256','--continuation-source-sha256','--measurement-source']);if(args.length<6||args.length>20||args.length%2)throw Error('Explicit fixture root, profile and generation required.');const options={};for(let i=0;i<args.length;i+=2){if(!allowed.has(args[i])||options[args[i]])throw Error('Invalid fixture host arguments.');options[args[i]]=args[i+1];}
 if(!options['--fixture-root']||!options['--data-dir']||!options['--generation']||options['--fixture-workload']&&!options['--fixture-plan'])throw Error('Explicit fixture root, profile, generation and plan required.');
 const protocol=options['--protocol']??'1';if(!['1','2'].includes(protocol))throw Error('Unsupported fixture protocol.');
 if(options['--measurement-source']!==undefined){const required=['--fixture-root','--data-dir','--generation','--protocol','--native-control','--fixture-plan','--fixture-workload','--measurement-source'];if(options['--measurement-source']!=='native-owned-v1'||Object.keys(options).length!==required.length||required.some(k=>!options[k])||options['--protocol']!=='2'||options['--native-control']!=='fixture'||options['--fixture-plan']!=='code-history-streams-v1'||options['--fixture-workload']!=='loaded-history')throw Error('Invalid private measurement mode.');await launchMeasurementFixture(options,privateDeadline);return;}
 if(options['--code-readback']){
  if(options['--code-readback']!=='native-headless-v1'||Object.keys(options).some(k=>!['--fixture-root','--data-dir','--generation','--code-readback'].includes(k)))throw Error('Exact isolated Code readback arguments required.');
  const {runNativeCodeReadbackHost}=await import('./native-code-readback.mjs');
  await runNativeCodeReadbackHost({fixtureRoot:options['--fixture-root'],dataDir:options['--data-dir'],generation:options['--generation'],ownerCapability:process.env.MUSEBENCH_RUST_OWNER_CAPABILITY});process.stdin.destroy();return;
 }
 if(options['--finance-preparation']){
  if(protocol!=='2'||!['native-headless-v1','native-headless-v3'].includes(options['--finance-preparation'])||Object.keys(options).some(k=>!['--fixture-root','--data-dir','--generation','--protocol','--finance-preparation'].includes(k)))throw Error('Exact isolated Finance preparation arguments required.');
  const {openNativeFinancePreparationHost}=await import('./native-finance-preparation.mjs');
  await openNativeFinancePreparationHost({fixtureRoot:options['--fixture-root'],dataDir:options['--data-dir'],generation:options['--generation'],ownerCapability:process.env.MUSEBENCH_RUST_OWNER_CAPABILITY,mode:options['--finance-preparation']});return;
 }
 if(options['--code-runtime-fixture']&&(protocol!=='2'||options['--code-runtime-fixture']!=='closed-v1'||options['--fixture-plan']||options['--benchmark-plan']))throw Error('Closed runtime requires explicit protocol-2 fixture mode without another plan.');
 if(options['--native-control']&&(protocol!=='2'||options['--native-control']!=='fixture'))throw Error('Native control requires explicit protocol-2 fixture mode.');
 let continuation;
 if(['--continuation-plan','--continuation-plan-sha256','--continuation-source-sha256'].some(k=>options[k]!==undefined)){
  if(protocol!=='2'||options['--native-control']!=='fixture'||options['--fixture-plan']!=='code-history-streams-v1'||options['--fixture-workload']!=='loaded-history'||options['--benchmark-plan']||options['--code-runtime-fixture'])throw Error('Exact native continuation launch mode required.');
  const {readNativeContinuationBinding}=await import('./continuation-host-binding.mjs');continuation=await readNativeContinuationBinding({fixtureRoot:options['--fixture-root'],dataDir:options['--data-dir'],file:options['--continuation-plan'],planSha256:options['--continuation-plan-sha256'],sourceSha256:options['--continuation-source-sha256']});
 }
 fixtureStartupStage='controller';
 const handle=await openFixtureController({fixtureRoot:options['--fixture-root'],dataDir:options['--data-dir'],generation:options['--generation'],ownerCapability:process.env.MUSEBENCH_RUST_OWNER_CAPABILITY,fixturePlan:options['--fixture-plan'],fixtureWorkload:options['--fixture-workload'],benchmarkPlan:options['--benchmark-plan'],codeRuntimeFixture:options['--code-runtime-fixture'],continuation});
 let workAdapter,settingsAdapter,retainedAdapter,schedulesAdapter,nativeFiles,platformAdapter,platformPrivate;
 if(protocol==='2'&&options['--native-control']==='fixture'&&process.env.MUSEBENCH_RUST_OWNER_CAPABILITY)platformAdapter=createNativePlatformHost({generation:options['--generation'],fixtureRoot:options['--fixture-root'],dataDir:options['--data-dir'],controller:handle.controller,send:frame=>platformPrivate?.send(frame)??false,onFatal:()=>platformPrivate?.onFatal(),budget:{tryAcquirePair:(...args)=>platformPrivate?.budget.tryAcquirePair(...args)??false,tryAcquire:(...args)=>platformPrivate?.budget.tryAcquire(...args)??false,release:(...args)=>platformPrivate?.budget.release(...args)}});
 try {
  if(protocol==='2'){
   const dataDir=options['--data-dir'],fixtureRoot=options['--fixture-root'],generation=options['--generation'];
   if(process.env.MUSEBENCH_RUST_OWNER_CAPABILITY){
    nativeFiles=await createNativeFileTransfer({profileDir:dataDir,generation,acquireOwnedOutput:(binding,jobId)=>workAdapter.acquireOwnedOutput(binding,jobId)});
   }
   schedulesAdapter=createSchedulesHostEndpoint({controller:handle.controller,generation});
   // These owners use separate stores after the controller has acquired its lease.
   // Join every opener before hello or cleanup so a late owner cannot outlive the lease.
   fixtureStartupStage='services';
   const results=await Promise.allSettled([
    openFixtureWork({fixtureRoot,dataDir,generation,nativeFiles,continuation}),
    openFixtureSettings({fixtureRoot,dataDir,generation,controller:handle.controller,nativePlatform:platformAdapter}),
    openFixtureRetainedServices({fixtureRoot,dataDir,generation,controller:handle.controller,ownerCapability:handle.ownerCapability}),
   ]);
   [workAdapter,settingsAdapter,retainedAdapter]=results.map(result=>result.status==='fulfilled'?result.value:undefined);
   const failed=results.findIndex(result=>result.status==='rejected');
   if(failed>=0){
    fixtureStartupStage=['work','settings','retained'][failed];
    throw results[failed].reason;
   }
  }
 }catch(error){
  const failures=[error];
  for(const owner of [nativeFiles,schedulesAdapter,retainedAdapter,settingsAdapter,platformAdapter,workAdapter,handle]){
   try{await owner?.close();}catch(closeError){failures.push(closeError);}
  }
  if(failures.length>1)throw new AggregateError(failures,'Fixture startup and owner cleanup failed.');
  throw error;
 }
 const codeOptions={controller:handle.controller,generation:options['--generation'],capabilities:['code.fixture.v1','code.fixture.tutorial-preview',...(options['--code-runtime-fixture']==='closed-v1'?['code.fixture.runtime']:[])]};
 const fixtureProjectRoot=await realpath(options['--fixture-root']);
 const authorizeProjectDirectory=async selected=>{
  const absolute=path.resolve(selected),relative=path.relative(fixtureProjectRoot,absolute);
  if(!relative || relative==='..'||relative.startsWith(`..${path.sep}`)||path.isAbsolute(relative))throw Error('Selected project is outside the disposable fixture root.');
  await noLinks(absolute);
  if(await realpath(absolute)!==absolute||(await lstat(absolute)).isDirectory()!==true)throw Error('Fixture project directory changed.');
 };
 const codePlatform=nativeFiles?createCodePlatformBinding({...codeOptions,transfer:nativeFiles,authorizeProjectDirectory}):undefined;
 const adapter=protocol==='1'?createRustHostAdapter({controller:handle.controller,generation:options['--generation']}):codePlatform??createRustCodeAdapter(codeOptions);
 // Shutdown may arrive while Windows provisions the fixture's private ACL.
 // Retain that initialization until it settles, then close its listener before
 // acknowledging controller persistence or releasing the owned profile.
 let controlReady;const controlInitialization=new Promise(resolve=>{controlReady=resolve;});
 let listenerClosing;const closeNativeListener=()=>listenerClosing??=(async()=>{const control=await controlInitialization;await control?.close();})();
 const close=adapter.close;let sourceClosing,ownerRelease;
 const closeSource=()=>sourceClosing??=(async()=>{await closeNativeListener();await handle.benchmark?.stop();let receipt,failure;try{await handle.prepareClose();}catch(error){failure=error;}try{receipt=await close();}catch(error){failure=failure?new AggregateError([failure,error],'Continuation capture and source close failed.'):error;}if(failure)throw failure;return receipt;})();
 const releaseOwner=()=>ownerRelease??=handle.close();
 const wrapped={...adapter,closeSource,releaseOwner,close:async()=>{const receipt=await closeSource();await releaseOwner();return receipt;}};
 const host=createRustHost({...(protocol==='1'?{adapter:wrapped}:{codeAdapter:wrapped,codePlatform,workAdapter,settingsAdapter,retainedAdapter,schedulesAdapter,nativeFiles,platformAdapter,bindPlatform:value=>{platformPrivate=value;},personalFactory:async privateTransport=>{
  // Lazy, host-owned closed fixture: only the explicit native constructor sends
  // personal requests. No user supplied URL, alternate profile or production site.
  await validateFixtureProfile({fixtureRoot:options['--fixture-root'],dataDir:options['--data-dir']});
  const file=path.join(options['--data-dir'],'meta-chat-pins.json');await noLinks(file);
  const [{createMetaChatPinStore},{startPersonalFixture}]=await Promise.all([import('../../electron/meta-chat-pins.mjs'),import('./personal-fixture.mjs')]);
  const store=createMetaChatPinStore(file);
  const metaPinStore={async read(owner){await noLinks(file);return store.read(owner);},async write(owner,rows){await noLinks(file);return store.write(owner,rows);}};
  const fixture=await startPersonalFixture({enabled:true});
  try{return createPersonalHostEndpoint({...privateTransport,windowId:'continuation-fixture',fixture,metaPinStore});}catch(error){await fixture.close();throw error;}
 },financeFactory:async keys=>{const dir=path.join(options['--data-dir'],'finance');await noLinks(dir);return openFixtureFinance({dir,generation:options['--generation'],keys,imports:nativeFiles?.financeImports});},nativeSemantics:true}),closeNativeListener,generation:options['--generation'],input:process.stdin,output:process.stdout,onDisconnect:()=>{process.exitCode=1;}});
 fixtureStartupStage='listener';
 try{controlReady(options['--native-control']?await openNativeFixtureControl(options['--data-dir'],handle.controller,host.nativeControl):null);}
 catch(error){controlReady(null);await host.close();throw error;}
}
if(process.argv[1]&&import.meta.url===pathToFileURL(path.resolve(process.argv[1])).href)main().catch(()=>{process.stderr.write('Rust fixture host startup rejected ['+fixtureStartupStage+'].\n');process.exitCode=1;});
