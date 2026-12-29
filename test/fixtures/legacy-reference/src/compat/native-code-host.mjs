import {runOrdinaryExecTurn} from './ordinary-exec-plan.mjs';
import {connectedExecState,disconnectedExecState,readOrdinaryExec,sameExecOwner} from './ordinary-exec-session.mjs';
import {readOrdinaryModelCatalog} from './ordinary-model-catalog.mjs';
import {readOrdinaryDiscovery} from './ordinary-discovery-inspection.mjs';
import {createOrdinaryFinanceStateAdmission} from './ordinary-finance-state.mjs';
import {importPreviewReads,importPreviewMutations} from './ordinary-conversation-import.mjs';
import {createManagedGitOwner} from '../controller/ordinary-managed-git.mjs';
import {createOrdinaryProjectChecks} from '../controller/ordinary-project-checks.mjs';
import {createOrdinaryProjectGrants} from '../controller/ordinary-project-open.mjs';
import path from 'node:path';
import {draftAttachmentRemovalMethod,draftFileAttachMethod,draftFileListMethod,draftImageAttachMethod} from '../shared/ordinary-draft-attachment.mjs';
const spentReadAdmissions=new WeakSet(),spentMutationAdmissions=new WeakSet(),spentWorkMutationAdmissions=new WeakSet(),spentFinanceAdmissions=new WeakSet(),spentSitesAdmissions=new WeakSet(),spentSpacesAdmissions=new WeakSet();
const optionalMutationMethods=['code.queue.send','code.runtime.connect','code.runtime.disconnect','code.runtime.models','code.message.send','code.work.stop',...importPreviewMutations,'code.checkpoint.restore','code.image.import'];
const mutationMethods=Object.freeze(['code.preview.inspect','code.review.accept','code.preview.start','code.preview.stop','code.error.clear','code.task.delete','code.activity.mark','code.draft.transfer','code.context.handoff','code.context.recent.prepare','code.context.recent.stage','code.context.recent.remove','code.context.recent.preference','code.lesson.propose','code.lesson.decide','code.refresh','code.check.run','code.validation.run','code.check.cancel','code.actions.run','code.worktree.setup','code.validation.save','code.reviewer.integrate','code.sidebar.move','code.project.open','code.workflow.save','code.workflow.delete','code.workflow.queue','code.chat.fork','code.session.recover','code.chat.side','code.queue.side','code.review.mark','code.queue.add','code.queue.enabled','code.queue.move','code.queue.beginEdit','code.queue.edit','code.queue.remove','code.queue.pause','code.plan.update','code.plan.approve','code.project.create','code.worktree.create','code.worktree.archive','code.worktree.recover','code.worktree.open','code.worktree.restore','code.import.remove','code.project.select','code.task.create','code.task.select','code.task.rename','code.task.flags','code.instructions.set','code.memories.set','code.prompts.read','code.draft.save','code.prompts.park','code.prompts.restore','code.prompts.remove','code.actions.save','code.runtime.options','code.goal.set','code.goal.pause']);
const readMethods=Object.freeze(['code.activity.read','hello','code.snapshot','code.projects.page','code.tasks.page','code.task.read','history.read','messageText.read','state.ack','shutdown','code.history.find','code.chats.search','code.worktrees.read','code.output.read','code.review.run','code.review.diff','code.review.file','code.review.feedback','code.review.checkpoint','code.review.filePage','code.context.inspect','code.source.navigate','code.actions.read']);

// The fixed ordinary worker supplies profile ownership, admitted methods and
// channel lifetime. This module composes the original controller for that owner.
const unavailable=message=>Object.assign(Error(message),{code:'unavailable'});
const invalid=message=>Object.assign(Error(message),{code:'invalid'});
const unknown=()=>Object.assign(Error('Ordinary source cleanup or admission is unconfirmed; parent ownership must be retained.'),{code:'unknown'});
const plain=value=>value!==null&&typeof value==='object'&&[Object.prototype,null].includes(Object.getPrototypeOf(value));
const absolute=value=>typeof value==='string'&&path.isAbsolute(value)&&!value.includes('\0');
const exact=(value,keys)=>plain(value)&&Object.keys(value).every(key=>keys.includes(key));
const environmentKeys=new Set(['PATH','PATHEXT','PSModulePath','SystemRoot','SystemDrive','windir','COMSPEC','TEMP','TMP','USERPROFILE','HOMEDRIVE','HOMEPATH','APPDATA','LOCALAPPDATA','ProgramFiles','ProgramFiles(x86)','ProgramW6432','CommonProgramFiles','CommonProgramFiles(x86)','CommonProgramW6432','OS','PROCESSOR_ARCHITECTURE','NUMBER_OF_PROCESSORS','USERNAME','USERDOMAIN','HOME','TMPDIR','LANG','LC_ALL','LC_CTYPE','XDG_CONFIG_HOME','XDG_DATA_HOME','XDG_CACHE_HOME']);
const noModels=()=>{throw unavailable('Models are unavailable in the initial ordinary Code source.');};
const noAdmission=()=>{throw unavailable('Ordinary Code source admission is unavailable until a verified A2 owner exists.');};
const loadRuntime=async()=>{
 const [{createCodeRuntime},{createExecRuntime},{createExtensionReview}]=await Promise.all([import('../runtime/selector.mjs'),import('../runtime/exec.mjs'),import('../runtime/extension-review.mjs')]);
 return{createCodeRuntime,createExecRuntime,createExtensionReview};
};
function connection(input){
 if(!exact(input,['browserTaskId','binary','workspaceRoot','transport','fullAccess','workspaceTools']))throw unavailable('Unsupported ordinary connection option.');
 if(input.transport!==undefined&&input.transport!=='exec'||input.workspaceTools!==undefined&&input.workspaceTools!==false)throw unavailable('Unsupported ordinary transport or workspace tools.');
 if(!absolute(input.workspaceRoot)||input.binary!==undefined&&!absolute(input.binary)||input.fullAccess!==undefined&&typeof input.fullAccess!=='boolean'||input.browserTaskId!==undefined&&(typeof input.browserTaskId!=='string'||input.browserTaskId.length<1||input.browserTaskId.length>200))throw invalid('Invalid ordinary connection metadata.');
 return input;
}
function rawAction(action,state){
 if(['sendMessage','mobileMessage'].includes(action?.type)&&state.task?.runOptions?.model)noModels();
 if(action?.type==='sendQueued'&&state.task?.promptQueue?.find(item=>item.id===action.id)?.runOptions?.model)noModels();
 if(action?.type==='connectMuse'){
  if(!exact(action,['type','binary','transport','fullAccess','workspaceTools']))throw unavailable('Unsupported ordinary raw Connect option.');
  if(action.transport!==undefined&&action.transport!=='exec'||action.workspaceTools!==undefined&&action.workspaceTools!==false)throw unavailable('Unsupported ordinary transport or workspace tools.');
 }
 if(action?.type==='setExecutionAccess'&&!exact(action,['type','taskId','fullAccess']))throw unavailable('Unsupported ordinary access option.');
}
function validateBinding(value){
 const keys=['scope','generation','dataDir','projectsDir','newProjectsDir','helperPath','profile','environment','assertCurrent','authorizeProject','resolveBinary'];
 if(!exact(value,keys)||keys.some(key=>!Object.hasOwn(value,key))||value.scope!=='ordinary-code-v1'||typeof value.generation!=='string'||!/^[A-Za-z0-9_-]{1,128}$/.test(value.generation)||['dataDir','projectsDir','newProjectsDir','helperPath','profile'].some(key=>!absolute(value[key]))||['assertCurrent','authorizeProject','resolveBinary'].some(key=>typeof value[key]!=='function'))throw invalid('Invalid private ordinary admission binding or profile.');
 if(!plain(value.environment)||Object.entries(value.environment).some(([key,item])=>!environmentKeys.has(key)||typeof item!=='string'||item.includes('\0'))||value.environment.USERPROFILE!==value.profile)throw invalid('Invalid admitted curated environment/profile.');
 return Object.freeze({...value,environment:Object.freeze({...value.environment})});
}
function runtimeFacade({binding,seams,load,isSourceClosing}){
 let owner,nativeSession,off,initializing,epoch=0,closed=false,connecting=false,cleanupUnknown=false,workspace,binary;
 let state={status:'unavailable',reason:'No Muse process is connected for this chat.',transport:'exec',permissionVerified:false,liveVerified:false,cleanup:'confirmed',messages:[],durableSessions:true};
 const listeners=new Set();
 const project=value=>({...value,...(cleanupUnknown?{status:'unavailable',permissionVerified:false,liveVerified:false,cleanup:'unconfirmed'}:{}),interactiveAvailable:false,modelsSupported:false,workspaceTools:false,publicWebEnabled:false});
 const snapshot=()=>structuredClone(project(state));
 const emit=()=>{for(const listener of listeners)try{listener(snapshot());}catch{/* Readers do not own runtime execution. */}};
 const read=()=>{if(owner)state=owner.snapshot();return state;};
 const markUnknown=()=>{cleanupUnknown=true;state={...state,status:'unavailable',permissionVerified:false,liveVerified:false,cleanup:'unconfirmed'};};
 const current=async ticket=>{
  if(closed||isSourceClosing()||ticket!==epoch)throw unavailable('Ordinary runtime closed or initialization changed.');
  await binding.assertCurrent();
  if(closed||isSourceClosing()||ticket!==epoch)throw unavailable('Ordinary runtime closed or initialization changed.');
  if(cleanupUnknown)throw unknown();
 };
 const authorize=async(input,ticket)=>{
  await current(ticket);
  const root=await binding.authorizeProject(input.workspaceRoot);await current(ticket);
  if(root!==input.workspaceRoot)throw invalid('Admitted project identity changed.');
  const executable=await binding.resolveBinary(input.binary);await current(ticket);
  if(!absolute(executable))throw unavailable('An admitted native executable capability is required.');
  return{...input,workspaceRoot:root,binary:executable,transport:'exec',fullAccess:input.fullAccess??false,workspaceTools:false};
 };
 const drain=async()=>{
  // Revoked admission must never prevent disconnect/inspection of an owner.
  if(owner){try{await owner.disconnect();}catch{markUnknown();}try{read();if(state.cleanup==='unconfirmed'||state.cleanup==='pending')markUnknown();}catch{markUnknown();}}
  if(cleanupUnknown)markUnknown();
 };
 async function connect(value={},probe){
  connection(value);
  if(nativeSession)throw unavailable('Disconnect this chat before checking another executable.');
  if(probe){
   if(owner||closed||initializing||connecting||cleanupUnknown||value.transport!=='exec'||value.fullAccess!==false||value.workspaceTools!==false)throw unavailable('Restricted exec connection is unavailable.');
   const ticket=++epoch;connecting=true;state={...state,status:'connecting',permissionVerified:false,liveVerified:false};emit();
   const operation=(async()=>{
    try{
     await current(ticket);
     const evidence=await probe();
     await current(ticket);
     if(evidence.root!==value.workspaceRoot||evidence.taskId!==value.browserTaskId)throw unavailable('The selected exec workspace changed.');
     nativeSession=evidence;state=connectedExecState(state,evidence);
    }catch(error){state=disconnectedExecState(state);throw error;}
    finally{connecting=false;emit();}
    return snapshot();
   })();
   initializing=operation;
   try{return await operation;}finally{if(initializing===operation)initializing=null;}
  }
  if(initializing||connecting)throw unavailable('Ordinary connection initialization is already active.');
  if(cleanupUnknown)throw unknown();
  const ticket=++epoch;connecting=true;state={...state,status:'connecting',permissionVerified:false,liveVerified:false};emit();
  const operation=(async()=>{
   try{
    const input=await authorize(value,ticket);
    if(!owner){
     const modules=await load();await current(ticket);
     const extensionReview=modules.createExtensionReview({dataDir:binding.dataDir,profile:binding.profile,environment:binding.environment,platform:'win32'});
     const options={...seams,environment:binding.environment,platform:'win32',helperPath:binding.helperPath,durableSessions:true,extensionReview,publicWebMcp:false,loadModels:noModels};
     owner=modules.createCodeRuntime({execFactory:()=>modules.createExecRuntime(options),mspFactory:()=>{throw unavailable('MSP is unavailable in the initial ordinary Code source.');}});
     off=owner.subscribe(()=>{read();if(!connecting&&!closed&&!isSourceClosing()){if(state.cleanup==='unconfirmed')markUnknown();emit();}});
    }
    await current(ticket);await owner.connect(input);await current(ticket);
    workspace=input.workspaceRoot;binary=input.binary;read();connecting=false;emit();return snapshot();
   }catch(error){
    await drain();if(!cleanupUnknown)state={...state,status:'unavailable',permissionVerified:false,liveVerified:false,cleanup:'confirmed'};
    connecting=false;emit();throw error;
   }
  })();
  initializing=operation;
  try{return await operation;}finally{if(initializing===operation)initializing=null;connecting=false;}
 }
 async function confirmNativeRelease(scope,release){
  if(!sameExecOwner(nativeSession,scope)||connecting||cleanupUnknown||closed)throw unavailable('No matching restricted exec connection is active.');
  const held=nativeSession;
  try{await release(scope);}catch(error){if(error.code==='exec-cleanup-unknown'){markUnknown();emit();}throw error;}
  // On acknowledgement the passive grant has been released, even if the window is closing.
  if(nativeSession===held){nativeSession=null;state=disconnectedExecState(state);emit();}
 }
 async function disconnect(){
  if(nativeSession){
   if(!closed&&!isSourceClosing())throw unavailable('Disconnect this chat through its selected native executable grant.');
   nativeSession=null;state=disconnectedExecState(state);
  }
  ++epoch;connecting=false;
  await drain();await initializing?.catch(()=>{});await drain();
  if(!cleanupUnknown)state={...state,status:'unavailable',permissionVerified:false,liveVerified:false,cleanup:'confirmed'};emit();return snapshot();
 }
 async function delegate(name,input){
  if(name==='send'&&input?.runOptions?.model)noModels();
  const ticket=epoch;await current(ticket);
  if(!owner||!workspace||!binary)throw unavailable('Connect the selected ordinary chat explicitly first.');
  const checked=await authorize({workspaceRoot:workspace,binary},ticket);
  if(checked.binary!==binary)throw unavailable('The admitted executable changed.');
  if(typeof owner[name]!=='function')throw unavailable('This operation is unavailable on ordinary exec.');
  return owner[name](input);
 }
 // Private ownership fact, never a wire-provided cleanup receipt. An acquired
 // runtime remains ineligible even after it later reports a normal shutdown.
 return Object.freeze({assertDisconnectAllowed(){if(nativeSession&&!isSourceClosing()&&!closed)throw unavailable('Release the selected native grant before disconnecting this chat.');},discardProvisional(scope){if(!sameExecOwner(nativeSession,scope))return false;nativeSession=null;state=disconnectedExecState(state);emit();return true;},ownsNativeSession:scope=>!closed&&!connecting&&!cleanupUnknown&&sameExecOwner(nativeSession,scope),confirmNativeRelease,assertUnowned(allowClosed=false){if(owner||nativeSession||initializing||connecting||cleanupUnknown||closed&&!allowClosed)throw unavailable('A runtime owner exists or its outcome is uncertain; local recovery is unavailable.');},snapshot,statusSnapshot(){const value=owner?.statusSnapshot?.()??state;return{status:value.status??null,cleanup:cleanupUnknown?'unconfirmed':value.cleanup??null,pending:!!value.pending,operationBusy:connecting||!!value.operationBusy,childrenBusy:!!value.childrenBusy};},subscribe(fn){if(typeof fn!=='function')throw invalid('Invalid runtime listener.');listeners.add(fn);return()=>listeners.delete(fn);},connect,disconnect,refreshModels:noModels,inspectDiscoverySources:(root,readPackages)=>readOrdinaryDiscovery(binding,root,readPackages),discoveryEpoch:()=>0,
  send:async(input,plan)=>{
   if(!plan)return delegate('send',input);
   if(input.mode!==plan.mode||!['plan','chat'].includes(input.mode)||input.mode==='chat'&&input.runOptions.approval!=='ask'||input.sessionId||input.imagePaths?.length||!sameExecOwner(nativeSession,plan.scope)||!state.permissionVerified||
      !['idle','completed','failed','cancelled'].includes(state.status))throw Object.assign(unavailable('The selected chat is not ready for this native turn.'),{inputAdmission:'not-sent'});
   const held=nativeSession,ticket=epoch;
   const owns=()=>!closed&&!isSourceClosing()&&!cleanupUnknown&&nativeSession===held&&ticket===epoch;
   const apply=patch=>{
    if(closed||nativeSession!==held||ticket!==epoch)return;
    state={...state,...patch};
    if(patch.cleanup==='unconfirmed')cleanupUnknown=true;
    emit();
   };
   return plan.run(input,apply,owns);
  },steer:input=>delegate('steer',input),answerInput:input=>delegate('answerInput',input),decide:input=>delegate('decide',input),compact:input=>delegate('compact',input),childControl:input=>delegate('childControl',input),inspectChild:input=>delegate('inspectChild',input),forkSession:input=>delegate('forkSession',input),readMcpServers:input=>delegate('readMcpServers',input),
  async close(){closed=true;++epoch;await disconnect();if(!cleanupUnknown){off?.();listeners.clear();}return snapshot();}});
}

/** Trusted seams are Node source-test/host dependencies, never page/RPC options.
 * Default admission remains unavailable until concrete A2 ownership exists. */
export async function openNativeCodeSource(input={},seams={}){
 if(!exact(input,['admission','ordinaryReadAdmission','ordinaryMutationAdmission','ordinaryWorkMutationAdmission','ordinaryFinanceAdmission','ordinarySitesAdmission','ordinarySpacesAdmission'])||!exact(seams,['verifyAdmission','verifyOrdinaryReadAdmission','verifyOrdinaryMutationAdmission','verifyOrdinaryWorkMutationAdmission','verifyOrdinaryFinanceAdmission','verifyOrdinarySitesAdmission','verifyOrdinarySpacesAdmission','runtimeSeams','loadRuntime']))throw invalid('Invalid ordinary source admission/seam options.');
 const verify=seams.verifyAdmission??noAdmission;
 if(typeof verify!=='function'||seams.loadRuntime!==undefined&&typeof seams.loadRuntime!=='function')throw invalid('Invalid ordinary source admission/seam.');
 const runtimeSeams=seams.runtimeSeams??{};
 if(!exact(runtimeSeams,['spawnProcess','stopProcess','verifyConfiguration','timeoutMs','runTimeoutMs'])||['spawnProcess','stopProcess','verifyConfiguration'].some(key=>runtimeSeams[key]!==undefined&&typeof runtimeSeams[key]!=='function'))throw invalid('Invalid runtime seam option.');
 const admission=input.admission,readAdmission=input.ordinaryReadAdmission;
 const binding=validateBinding(await verify(admission));await binding.assertCurrent();
 let readBinding;
 if(readAdmission!==undefined){
  if(!readAdmission||typeof readAdmission!=='object'||Array.isArray(readAdmission))throw invalid('Invalid private ordinary read admission.');
  if(spentReadAdmissions.has(readAdmission))throw unavailable('Ordinary read admission is already spent.');
  if(typeof seams.verifyOrdinaryReadAdmission!=='function')throw unavailable('Ordinary read admission has no production owner verifier.');
  const result=await seams.verifyOrdinaryReadAdmission(readAdmission);
  // Recognition consumes the private capability even if its descriptor fails.
  // Recheck after the await so concurrent recognitions cannot both construct.
  if(spentReadAdmissions.has(readAdmission))throw unavailable('Ordinary read admission is already spent.');
  spentReadAdmissions.add(readAdmission);
  if(!exact(result,['sourceAdmission','generation','scope','epoch','methods','assertCurrent'])||result.sourceAdmission!==admission||result.generation!==binding.generation||result.scope!=='ordinary-code-v1'||typeof result.epoch!=='string'||!/^[A-Za-z0-9_-]{1,128}$/.test(result.epoch)||typeof result.assertCurrent!=='function'||!Array.isArray(result.methods)||new Set(result.methods).size!==result.methods.length||result.methods.some(method=>!readMethods.includes(method)&&!importPreviewReads.includes(method)&&method!=='code.image.read'&&method!=='code.discovery.inspect')||readMethods.some(method=>!result.methods.includes(method)))throw invalid('Ordinary read admission binding mismatch.');
  readBinding=Object.freeze({...result,methods:Object.freeze([...result.methods])});await binding.assertCurrent();await readBinding.assertCurrent();
 }
 let mutationBinding;
 if(input.ordinaryMutationAdmission!==undefined){
  const token=input.ordinaryMutationAdmission;if(!readBinding||!token||typeof token!=='object'||Array.isArray(token)||typeof seams.verifyOrdinaryMutationAdmission!=='function')throw unavailable('No private ordinary mutation owner.');
  if(spentMutationAdmissions.has(token))throw unavailable('Ordinary mutation admission already spent.');const result=await seams.verifyOrdinaryMutationAdmission(token);if(spentMutationAdmissions.has(token))throw unavailable('Ordinary mutation admission already spent.');spentMutationAdmissions.add(token);
  if(!exact(result,['sourceAdmission','generation','scope','epoch','methods','assertCurrent','acquireOperation','assertOperation','commitResponse','releaseOperation','draftAttachmentRemoval','draftFileSelection','draftImageSelection','execPlan','execChat'])||result.execChat!==undefined&&result.execChat!==true||result.execPlan!==undefined&&result.execPlan!==true||result.draftAttachmentRemoval!==undefined&&result.draftAttachmentRemoval!==true||result.draftFileSelection!==undefined&&result.draftFileSelection!==true||result.draftImageSelection!==undefined&&result.draftImageSelection!==true||result.sourceAdmission!==admission||result.generation!==binding.generation||result.scope!=='ordinary-code-v1'||result.epoch!==readBinding.epoch||typeof result.assertCurrent!=='function'||!Array.isArray(result.methods)||new Set(result.methods).size!==result.methods.length||result.methods.some(method=>!mutationMethods.includes(method)&&!optionalMutationMethods.includes(method))||mutationMethods.some(method=>!result.methods.includes(method)))throw invalid('Ordinary mutation admission binding mismatch.');
  if(['acquireOperation','assertOperation','commitResponse','releaseOperation'].every(key=>typeof result[key]==='function')){mutationBinding=Object.freeze({...result,methods:Object.freeze([...result.methods])});await binding.assertCurrent();await readBinding.assertCurrent();await mutationBinding.assertCurrent();}
 }
 let workMutationBinding;
 if(input.ordinaryWorkMutationAdmission!==undefined){
  const token=input.ordinaryWorkMutationAdmission;
  if(!readBinding||!token||typeof token!=='object'||Array.isArray(token)||typeof seams.verifyOrdinaryWorkMutationAdmission!=='function'||spentWorkMutationAdmissions.has(token))throw unavailable('No private Work mutation owner.');
  const result=await seams.verifyOrdinaryWorkMutationAdmission(token);
  if(spentWorkMutationAdmissions.has(token))throw unavailable('Work mutation admission already spent.');spentWorkMutationAdmissions.add(token);
  if(!exact(result,['sourceAdmission','generation','scope','epoch','assertCurrent'])||result.sourceAdmission!==admission||result.generation!==binding.generation||result.scope!=='ordinary-work-rename-v1'||result.epoch!==readBinding.epoch||typeof result.assertCurrent!=='function')throw invalid('Work mutation admission binding mismatch.');
  workMutationBinding=Object.freeze({...result});await binding.assertCurrent();await readBinding.assertCurrent();await workMutationBinding.assertCurrent();
 }
 let financeBinding;
 if(input.ordinaryFinanceAdmission!==undefined){
  const token=input.ordinaryFinanceAdmission;if(!readBinding||!token||typeof token!=='object'||Array.isArray(token)||typeof seams.verifyOrdinaryFinanceAdmission!=='function'||spentFinanceAdmissions.has(token))throw unavailable('No private Finance owner.');
  const result=await seams.verifyOrdinaryFinanceAdmission(token);if(spentFinanceAdmissions.has(token))throw unavailable('Finance admission already spent.');spentFinanceAdmissions.add(token);
  if(!exact(result,['sourceAdmission','generation','scope','epoch','assertCurrent'])||result.sourceAdmission!==admission||result.generation!==binding.generation||result.scope!=='ordinary-finance-v1'||result.epoch!==readBinding.epoch||typeof result.assertCurrent!=='function')throw invalid('Finance admission binding mismatch.');
  financeBinding=Object.freeze({...result});await binding.assertCurrent();await readBinding.assertCurrent();await financeBinding.assertCurrent();
 }
 let sitesBinding;
 if(input.ordinarySitesAdmission!==undefined){
  const token=input.ordinarySitesAdmission;if(spentSitesAdmissions.has(token))throw unavailable('Sites admission already spent.');
  const result=await seams.verifyOrdinarySitesAdmission(token);if(spentSitesAdmissions.has(token))throw unavailable('Sites admission already spent.');spentSitesAdmissions.add(token);
  if(!exact(result,['sourceAdmission','generation','scope','epoch','assertCurrent'])||result.sourceAdmission!==admission||result.generation!==binding.generation||result.scope!=='ordinary-sites-v1'||result.epoch!==readBinding.epoch||typeof result.assertCurrent!=='function')throw invalid('Sites admission binding mismatch.');
  sitesBinding=Object.freeze({...result});await sitesBinding.assertCurrent();
 }
 let spacesBinding;
 if(input.ordinarySpacesAdmission!==undefined){const token=input.ordinarySpacesAdmission;if(spentSpacesAdmissions.has(token))throw unavailable('Spaces admission already spent.');const result=await seams.verifyOrdinarySpacesAdmission(token);if(spentSpacesAdmissions.has(token))throw unavailable('Spaces admission already spent.');spentSpacesAdmissions.add(token);if(!exact(result,['sourceAdmission','generation','scope','epoch','assertCurrent'])||result.sourceAdmission!==admission||result.generation!==binding.generation||result.scope!=='ordinary-spaces-v1'||result.epoch!==readBinding.epoch||typeof result.assertCurrent!=='function')throw invalid('Spaces admission mismatch.');spacesBinding=Object.freeze({...result});await spacesBinding.assertCurrent();}
 const ordinaryOwner=mutationBinding?Object.freeze({}):undefined;
 const {createController,scheduleRootIdentity}=await import('../controller/index.mjs');await binding.assertCurrent();
 for(const root of new Set([binding.projectsDir,binding.newProjectsDir])){if(await binding.authorizeProject(root)!==root)throw invalid('Admitted project identity changed.');await binding.assertCurrent();}
 const facades=new Set();let original,ordinaryAdapter,ordinaryWork,workOpening,ordinaryFinance,financeOpening,ordinarySites,sitesOpening,ordinarySpaces,spacesOpening,ordinaryRender,renderOpening,ordinaryPersonal,personalOpening,closing=false,closePromise,sourceQueue=Promise.resolve();
 // Private source-owner seam only: no C0 or renderer method is exposed here.
 const openWorkReader=({publishWorkFile}={})=>workOpening??=(async()=>{
  if(closing)throw unavailable('Ordinary source is closing.');
  await binding.assertCurrent();await readBinding.assertCurrent();
  const {openOrdinaryWorkReader}=await import('./ordinary-work-reader.mjs');
  if(publishWorkFile!==undefined&&typeof publishWorkFile!=='function')throw invalid('Invalid Work publication binding.');
  const reader=await openOrdinaryWorkReader({...binding,assertWorkMutation:workMutationBinding&&publishWorkFile?async()=>{if(closing)throw unavailable('Ordinary source is closing.');await workMutationBinding.assertCurrent();await binding.assertCurrent();await readBinding.assertCurrent();}:undefined,publishWorkFile:workMutationBinding?publishWorkFile:undefined,assertCurrent:async()=>{if(closing)throw unavailable('Ordinary source is closing.');await binding.assertCurrent();await readBinding.assertCurrent();await binding.assertCurrent();if(closing)throw unavailable('Ordinary source is closing.');}});
  ordinaryWork=reader;if(closing){await reader.close();throw unavailable('Ordinary source is closing.');}return reader;
 })();
 const assertFinanceCurrent=async()=>{if(!financeBinding||closing)throw unavailable('Ordinary Finance unavailable.');await binding.assertCurrent();await readBinding.assertCurrent();await financeBinding.assertCurrent();if(closing)throw unavailable('Ordinary source is closing.');};
 const financeState=createOrdinaryFinanceStateAdmission(assertFinanceCurrent,()=>financeOpening??null);
 const openFinance=({keys,publishFile,confirmCold}={})=>financeOpening??=(async()=>{
  if(!financeBinding||closing||typeof keys?.request!=='function'||typeof publishFile!=='function')throw unavailable('Ordinary Finance unavailable.');
  const {openOrdinaryFinance}=await import('./ordinary-finance-owner.mjs');
  const owner=await openOrdinaryFinance({dataDir:binding.dataDir,generation:binding.generation,keys,publishFile,assertCurrent:assertFinanceCurrent});
  try{await financeState.handoff(owner,confirmCold);}catch(e){await owner.close();throw e;}
  ordinaryFinance=owner;if(closing){await owner.close();throw unavailable('Ordinary source is closing.');}return owner;
 })().catch(e=>{financeOpening=undefined;throw e;});
 const openSites=({publishLocalFile}={})=>sitesOpening??=(async()=>{
  if(!sitesBinding||closing||typeof publishLocalFile!=='function')throw unavailable('Ordinary Sites unavailable.');
  const {openOrdinarySites}=await import('./ordinary-sites-owner.mjs');
  const current=async()=>{if(closing)throw unavailable('Ordinary source is closing.');await binding.assertCurrent();await readBinding.assertCurrent();await sitesBinding.assertCurrent();};
  const owner=await openOrdinarySites({dataDir:path.join(binding.dataDir,'sites'),assertCurrent:current,assertMutation:current,publishLocalFile});ordinarySites=owner;if(closing){await owner.close();throw unavailable('Ordinary source is closing.');}return owner;
 })();
 const openSpaces=({keys,publishFile}={})=>spacesOpening??=(async()=>{
  if(!spacesBinding||closing||typeof keys?.request!=='function'||typeof publishFile!=='function')throw unavailable('Ordinary Spaces unavailable.');
  const {openOrdinarySpaces}=await import('./ordinary-spaces-owner.mjs'),{createSpacesProtection}=await import('./spaces-protection.mjs');
  const current=async()=>{if(closing)throw unavailable('Ordinary source is closing.');await binding.assertCurrent();await readBinding.assertCurrent();await spacesBinding.assertCurrent();};
  const owner=await openOrdinarySpaces({dataDir:path.join(binding.dataDir,'spaces'),assertCurrent:current,protection:createSpacesProtection(keys),publishFile});ordinarySpaces=owner;if(closing){await owner.close();throw unavailable('Ordinary source is closing.');}return owner;
 })();
 const openWorkRender=({publishWorkFile}={})=>renderOpening??=(async()=>{
  if(closing)throw unavailable('Ordinary source is closing.');const reader=await openWorkReader({publishWorkFile});
  const {createOrdinaryWorkRenderBridge}=await import('./ordinary-work-render-bridge.mjs');
  const current=async()=>{if(closing)throw unavailable('Ordinary source is closing.');await binding.assertCurrent();await readBinding.assertCurrent();};
  const owner=createOrdinaryWorkRenderBridge({dataDir:binding.dataDir,generation:binding.generation,assertCurrent:current,reader});ordinaryRender=owner;return owner;
 })();
 const personalAvailable=async()=>{if(closing)return false;try{const {inspectOrdinaryPersonal}=await import('./ordinary-personal-owner.mjs');await inspectOrdinaryPersonal({dataDir:binding.dataDir,assertCurrent:async()=>{await binding.assertCurrent();await readBinding.assertCurrent();}});return true;}catch{return false;}};
 const openPersonal=options=>personalOpening??=(async()=>{if(closing||!await personalAvailable())throw unavailable('Offline Personal unavailable.');const {openOrdinaryPersonal}=await import('./ordinary-personal-owner.mjs');const owner=await openOrdinaryPersonal({...options,dataDir:binding.dataDir,generation:binding.generation,assertCurrent:async()=>{if(closing)throw unavailable('Ordinary source is closing.');await binding.assertCurrent();await readBinding.assertCurrent();}});ordinaryPersonal=owner;if(closing){owner.disconnect();await owner.close();throw unavailable('Ordinary source is closing.');}return owner;})();
 const managedGit=createManagedGitOwner({dataDir:binding.dataDir,helperPath:binding.helperPath,assertCurrent:async()=>{if(closing)throw unavailable('Ordinary source closing.');await binding.assertCurrent();},authorizeDirectory:binding.authorizeProject});
 const drainSource=()=>closePromise??=(async()=>{
  closing=true;let failure=false,persisted=false;
  try{await binding.assertCurrent();}catch{failure=true;}
  if(personalOpening)try{await personalOpening;}catch{failure=true;}
  if(ordinaryPersonal)try{await ordinaryPersonal.close();}catch{failure=true;}
  if(renderOpening)try{await renderOpening;}catch(error){if(error instanceof AggregateError)failure=true;}
  if(ordinaryRender)try{await ordinaryRender.close();}catch{failure=true;}
  if(spacesOpening)try{await spacesOpening;}catch(error){if(error instanceof AggregateError)failure=true;}
  if(ordinarySpaces)try{await ordinarySpaces.close();}catch{failure=true;}
  if(sitesOpening)try{await sitesOpening;}catch(error){if(error instanceof AggregateError)failure=true;}
  if(ordinarySites)try{await ordinarySites.close();}catch{failure=true;}
  if(financeOpening)try{await financeOpening;}catch(error){if(error instanceof AggregateError)failure=true;}
  if(ordinaryFinance)try{await ordinaryFinance.close();}catch{failure=true;}
  if(workOpening)try{await workOpening;}catch(error){if(error instanceof AggregateError)failure=true;}
  if(ordinaryWork)try{await ordinaryWork.close();}catch{failure=true;}
  try{await managedGit.close();}catch{failure=true;}
  try{await original?.close();persisted=!!original;}catch{failure=true;}
  await sourceQueue.catch(()=>{});
  for(const facade of facades){try{const final=await facade.close();if(final.cleanup==='unconfirmed'||final.cleanup==='pending')failure=true;}catch{failure=true;}}
  if(failure||!persisted)throw unknown();
  return{persistenceDrained:true,termination:'owner-must-confirm'};
 })();
 const closeSource=()=>ordinaryAdapter?ordinaryAdapter.endpoint.close():drainSource();
 try{
  let ordinaryProjectChecks;
  if(process.platform==='win32' && mutationBinding){
   try{
    ordinaryProjectChecks=await createOrdinaryProjectChecks({
     helperPath:binding.helperPath,
     profile:binding.profile,
     assertCurrent:()=>binding.assertCurrent(),
     authorizeProject:root=>binding.authorizeProject(root),
    });
   }catch(error){
    // Older read-only profiles can open without an on-disk Job helper.
    // The controller refuses execution when no process owner was acquired.
    if(error?.code!=='ENOENT')throw error;
    await binding.assertCurrent();
   }
  }
  original=await createController({dataDir:binding.dataDir,projectsDir:binding.projectsDir,newProjectsDir:binding.newProjectsDir,executionPolicy:'ordinary-code-only-v1',ordinaryProjectChecks,ordinaryOwner,managedGit,onOrdinaryDraftChanged:mutationBinding?()=>ordinaryAdapter?.invalidateDraft():undefined,schedulePollMs:0,discoverModels:noModels,runtimeFactory(){const facade=runtimeFacade({binding,seams:runtimeSeams,load:seams.loadRuntime??loadRuntime,isSourceClosing:()=>closing});facades.add(facade);return facade;}});
  await binding.assertCurrent();
 }catch(error){closing=true;let failed=!!original;try{await original?.close();}catch{failed=true;}for(const facade of facades)try{if((await facade.close()).cleanup==='unconfirmed')failed=true;}catch{failed=true;}if(failed)throw unknown();throw error;}
 // Explicit finite source surface. No spread/proxy or raw controller escape.
 // Bound/wire admission deliberately stays unavailable until reviewed C scope.
 const controller=Object.freeze({getState:()=>original.getState(),ordinaryManagedGitSupported:()=>managedGit.available(),readCodeSchedules:()=>original.readCodeSchedules(),readCodeSelection:()=>original.readCodeSelection(),readCodeDraftRevision:value=>original.readCodeDraftRevision(value),subscribe:fn=>original.subscribe(fn),tickCodeSchedules:()=>original.tickCodeSchedules(),
  dispatch(action){
   const operation=sourceQueue.then(async()=>{
    try{
     if(closing)throw unavailable('Ordinary source is closed.');
     const cleanup=['disconnectMuse','cancelCheck','stopPreview','stopWork','pauseQueue','removeQueued','pauseGoalContinuation','cancelReviewers'].includes(action?.type)||action?.type==='codeSchedule'&&['pause','stop','remove'].includes(action.operation);
     if(!cleanup)await binding.assertCurrent();
     const state=original.getState();rawAction(action,state);
     if(!cleanup){
      if(['createProject','createDemo','createCommandCopy','createWorktree','openWorktree','recoverWorktree','archiveWorktree','restoreWorktree'].includes(action?.type))throw unavailable('A separate ordinary project/worktree capability is unavailable.');
      let root=state.activeProject?.root;
      if(action?.type==='openProject')root=action.path;
      if(action?.type==='selectProject')root=state.projects.find(row=>row.id===action.id)?.root;
      if(['selectTask','mobileSelect','forkTask','createSideChat','openQueuedSideChat'].includes(action?.type)){
       const taskId=action.type==='selectTask'?action.id:action.taskId??state.task?.id,task=state.tasks.find(row=>row.id===taskId);root=state.projects.find(row=>row.id===task?.projectId)?.root;
      }
      if(root){if(await binding.authorizeProject(root)!==root)throw invalid('Admitted project identity changed.');await binding.assertCurrent();}
     }
     return original.dispatch(action);
    }catch(error){return{...original.getState(),error:error.message};}
   });
   sourceQueue=operation.then(()=>{},()=>{});return operation;
  },
  dispatchBoundCode(){return Promise.resolve({dispatch:'not-started',outcome:'rejected',error:{code:'unavailable',message:'Ordinary bound Code scope is unavailable until reviewed C admission exists.'}});},close:closeSource});
 if(!readBinding)return Object.freeze({controller,closeSource});
 try{
  const {createNativeOrdinaryCodeAdapter}=await import('./native-ordinary-code-adapter.mjs');await binding.assertCurrent();await readBinding.assertCurrent();
  const {createOrdinaryBoundCodeOperation,createOrdinaryDraftAttachmentOperation}=mutationBinding?await import('../controller/native-code-boundary.mjs'):{};
  const currentMutation=async()=>{if(closing)throw unavailable('Ordinary source is closing.');await binding.assertCurrent();await readBinding.assertCurrent();await mutationBinding.assertCurrent();await binding.assertCurrent();if(closing)throw unavailable('Ordinary source is closing.');};
  const fence=async(state,operation)=>{await currentMutation();if(operation.method==='code.message.send'&&state.task?.mode!=='muse'||['code.chat.fork','code.session.recover'].includes(operation.method)){for(const facade of facades)facade.assertUnowned();}const p=operation.params,ids=new Set();if(operation.method==='code.project.create'){if(await binding.authorizeProject(binding.newProjectsDir)!==binding.newProjectsDir)throw invalid('New project root changed.');await currentMutation();}if(p.target?.projectId)ids.add(p.target.projectId);if(['code.worktree.create','code.worktree.archive','code.worktree.recover','code.worktree.open','code.worktree.restore'].includes(operation.method))ids.add(p.projectId);if(p.owner?.projectId)ids.add(p.owner.projectId);if(operation.method.startsWith('code.prompts.'))ids.add(p.projectId);if(operation.method==='code.project.select')ids.add(p.id);if(operation.method==='code.draft.transfer')ids.add(p.projectId);if(operation.method==='code.reviewer.integrate'){const parent=state.task?.reviewContract?.parentProjectId;if(!parent)throw invalid('Reviewer parent unavailable.');ids.add(parent);}if(operation.method==='code.context.handoff'){const task=state.tasks.find(row=>row.id===p.targetTaskId);if(!task)throw invalid('Handoff recipient unavailable.');ids.add(task.projectId);}if(operation.method==='code.task.select'){const task=state.tasks.find(row=>row.id===p.id);if(!task)throw invalid('Destination task unavailable.');ids.add(task.projectId);}for(const id of ids){const project=state.projects.find(row=>row.id===id);if(!project||await binding.authorizeProject(project.root)!==project.root)throw invalid('Project owner changed.');await currentMutation();const latest=original.getState(),fresh=latest.projects.find(row=>row.id===id);if(!fresh||fresh.root!==project.root||operation.method==='code.task.select'&&!latest.tasks.some(row=>row.id===p.id&&row.projectId===state.tasks.find(item=>item.id===p.id)?.projectId))throw invalid('Project owner changed.');}};
  const leaseAssert=lease=>{if(mutationBinding.assertOperation(lease)!==true)throw unavailable('Ordinary operation lease is unavailable.');return true;};
  const acquireOperation=async(request,contentOwner)=>{
   if(!mutationBinding||(![...mutationBinding.methods,'messageText.read','code.checkpoint.restore'].includes(request.method)
    &&!(mutationBinding.draftAttachmentRemoval===true&&request.method===draftAttachmentRemovalMethod)
    &&!(mutationBinding.draftFileSelection===true&&[draftFileListMethod,draftFileAttachMethod].includes(request.method))
    &&!(mutationBinding.draftImageSelection===true&&request.method===draftImageAttachMethod)))throw unavailable('Ordinary operation lease is unavailable.');
   const state=original.getState(),p=request.params,owners=[];const add=owner=>{if(!owner)return;const project=state.projects.find(row=>row.id===owner.projectId);if(!project||owner.taskId!==null&&!state.tasks.some(row=>row.id===owner.taskId&&row.projectId===owner.projectId))throw invalid('Operation owner changed.');if(!owners.some(row=>row.projectId===owner.projectId&&row.taskId===owner.taskId))owners.push(Object.freeze({projectId:owner.projectId,taskId:owner.taskId,root:project.root}));};
   if(request.method==='code.draft.transfer'){add({projectId:p.projectId,taskId:null});add({projectId:p.projectId,taskId:p.targetTaskId});}else if(request.method.startsWith('code.prompts.'))add({projectId:p.projectId,taskId:p.taskId});else if(request.method==='code.draft.save'||request.method==='code.image.import'||[draftAttachmentRemovalMethod,draftFileListMethod,draftFileAttachMethod,draftImageAttachMethod].includes(request.method))add(p.owner);else if(request.method==='messageText.read')add(contentOwner);else{add(p.target);if(['code.project.create','code.project.open'].includes(request.method)){}else if(['code.worktree.create','code.worktree.archive','code.worktree.recover','code.worktree.open','code.worktree.restore'].includes(request.method)){add({projectId:p.projectId,taskId:null});}else if(request.method==='code.reviewer.integrate'){const c=state.task?.reviewContract;if(!c)throw invalid('Reviewer parent unavailable.');add({projectId:c.parentProjectId,taskId:c.parentTaskId});}else if(request.method==='code.context.handoff'){const target=state.tasks.find(row=>row.id===p.targetTaskId);if(!target)throw invalid('Handoff recipient unavailable.');add({projectId:target.projectId,taskId:target.id});}else if(request.method==='code.project.select')add({projectId:p.id,taskId:null});else if(request.method==='code.import.remove'||request.method==='code.message.send'||importPreviewMutations.includes(request.method)){}else if(request.method.startsWith('code.preview.')||request.method==='code.review.accept'||request.method==='code.error.clear'||request.method==='code.task.delete'||request.method==='code.activity.mark'||request.method.startsWith('code.context.recent.')||request.method.startsWith('code.lesson.')||request.method==='code.refresh'||['code.check.run','code.validation.run','code.check.cancel','code.work.stop','code.actions.run','code.worktree.setup'].includes(request.method)||request.method==='code.validation.save'||request.method==='code.sidebar.move'||request.method==='code.instructions.set'||request.method==='code.memories.set'||request.method.startsWith('code.queue.')||['code.chat.fork','code.session.recover','code.chat.side'].includes(request.method)||request.method==='code.review.mark'||request.method==='code.checkpoint.restore'||request.method.startsWith('code.workflow.')||['code.plan.update','code.plan.approve','code.actions.save','code.runtime.options','code.runtime.models','code.runtime.connect','code.runtime.disconnect','code.goal.set','code.goal.pause'].includes(request.method)){}else if(request.method==='code.task.create'){if(!p.target?.projectId)throw invalid('Select a project before creating a chat.');}else{const task=state.tasks.find(row=>row.id===p.id);if(!task)throw invalid('Operation destination changed.');add({projectId:task.projectId,taskId:task.id});}}
   if(!owners.length&&!['code.project.create','code.project.open'].includes(request.method))throw invalid('Operation owner is unavailable.');const context=Object.freeze({...(request.method==='code.project.create'?{creationRoot:binding.newProjectsDir}:{}),sourceIdentity:admission,generation:binding.generation,scope:'ordinary-code-v1',readEpoch:readBinding.epoch,mutationEpoch:mutationBinding.epoch,requestId:request.requestId,method:request.method,params:p,owners:Object.freeze(owners),...(request.method==='messageText.read'?{bodyRef:p.bodyRef,cursor:p.cursor??null}:{})});
   return mutationBinding.acquireOperation(context);
  };
  const projectGrants=mutationBinding?createOrdinaryProjectGrants({selection:()=>original.readCodeSelection(),authorizeProject:root=>binding.authorizeProject(root),assertCurrent:currentMutation}):null;
  ordinaryAdapter=createNativeOrdinaryCodeAdapter({registerProjectDirectory:projectGrants?.register,resolveProjectDirectory:projectGrants?.consume,generation:binding.generation,readMethods:readBinding.methods,mutationMethods:mutationBinding?.methods??[],assertMutation:mutationBinding?currentMutation:undefined,
   acquireOperation:mutationBinding?acquireOperation:undefined,assertOperation:mutationBinding?leaseAssert:undefined,commitResponse:mutationBinding?((lease,response)=>mutationBinding.commitResponse(lease,response)):undefined,releaseOperation:mutationBinding?(lease=>mutationBinding.releaseOperation(lease)):undefined,
   dispatchMutation:mutationBinding?((request,lease,review,nativeReader)=>{let operation;try{const reviewedPrompt=request.method.startsWith('code.prompts.')?review:undefined,reviewedProject=request.method==='code.instructions.set'?review:undefined,reviewedMemories=request.method==='code.memories.set'?review:undefined,reviewedWorktree=['code.worktree.create','code.worktree.archive','code.worktree.recover','code.worktree.restore'].includes(request.method)?{...review,storageRoot:path.join(binding.projectsDir,'worktrees'),authorizeDirectory:async root=>{await currentMutation();const result=await binding.authorizeProject(root);await currentMutation();return result;}}:request.method==='code.worktree.open'?{...review,authorizeDestination:async root=>{await currentMutation();const storage=path.join(binding.projectsDir,'worktrees'),relative=path.relative(storage,root),parts=relative.split(path.sep);if(parts.length!==2||!/^[a-f0-9]{64}$/.test(parts[0])||parts[1]!==request.params.id||path.join(storage,...parts)!==root)throw invalid('Worktree is outside managed storage.');if(await binding.authorizeProject(root)!==root)throw invalid('Managed worktree identity changed.');await currentMutation();}}:undefined;operation=createOrdinaryBoundCodeOperation({operationId:request.requestId,method:request.method,params:reviewedPrompt?.id?{...request.params,id:reviewedPrompt.id}:request.params},{owner:ordinaryOwner,authorize:fence,assertLease:()=>leaseAssert(lease),...(['code.preview.start','code.preview.stop','code.preview.inspect','code.review.accept'].includes(request.method)?{reviewedPreview:review}:{}),reviewedPrompt,reviewedProject,reviewedMemories,reviewedWorktree,...(request.method==='code.actions.save'?{reviewedActions:review}:{}),...(request.method.startsWith('code.queue.')&&request.method!=='code.queue.side'?{reviewedQueue:review}:{}),...(['code.chat.fork','code.session.recover','code.chat.side','code.queue.side'].includes(request.method)?{reviewedSide:review}:{}),...(['code.plan.update','code.plan.approve'].includes(request.method)?{reviewedPlan:review}:{}),...(request.method==='code.review.mark'?{reviewedRun:review}:{}),...(request.method==='code.project.open'?{reviewedProjectOpen:review}:{}),...(request.method==='code.sidebar.move'?{reviewedSidebar:review}:{}),...(request.method==='code.import.remove'?{reviewedImport:review}:{}),...(request.method==='code.message.send'?{reviewedJournal:review}:{}),...(request.method.startsWith('code.workflow.')?{reviewedWorkflow:review}:{}),...(['code.check.run','code.validation.run','code.check.cancel','code.work.stop','code.actions.run','code.worktree.setup'].includes(request.method)?{reviewedCheck:review}:{}),...(request.method==='code.validation.save'?{reviewedValidation:review}:{}),...(request.method==='code.reviewer.integrate'?{reviewedReviewer:review}:{}),...(request.method==='code.checkpoint.restore'?{reviewedCheckpoint:review}:{}),...(request.method.startsWith('code.context.recent.')?{reviewedContext:review}:{}),...(request.method==='code.context.handoff'?{reviewedHandoff:review}:{}),...(request.method==='code.draft.transfer'?{reviewedTransfer:review}:{}),...(request.method.startsWith('code.lesson.')?{reviewedLesson:review}:{}),...(['code.error.clear','code.task.delete','code.activity.mark'].includes(request.method)?{reviewedLifecycle:review}:{})});}catch(error){return Promise.resolve({dispatch:'not-started',outcome:'rejected',error});}let read=nativeReader;
    if(['code.message.send','code.queue.send'].includes(request.method)){
     const mode=request.method==='code.queue.send'?'plan':request.params.mode;
     const admitted=mode==='plan'?mutationBinding.execPlan:mode==='chat'&&mutationBinding.execChat;
     read=admitted&&nativeReader?(params,apply,owns)=>runOrdinaryExecTurn(binding,params,nativeReader,apply,owns,mode):undefined;
    }
    if(nativeReader&&request.method==='code.runtime.models')read=scope=>readOrdinaryModelCatalog(binding,facades,scope,nativeReader);
    if(nativeReader&&['code.runtime.connect','code.runtime.disconnect'].includes(request.method))read=scope=>readOrdinaryExec(binding,request.method,scope,nativeReader);
    return original.dispatchBoundCode(operation,read).then(async result=>{if(request.method==='code.project.open'&&result.outcome==='applied'){try{await review.verifyIdentity();}catch{return{dispatch:'started',outcome:'unknown',error:{code:'unknown',message:'Opened project identity could not be confirmed.'}};}}return result;});}):undefined,
   dispatchDraftAttachmentRemoval:mutationBinding?.draftAttachmentRemoval===true?((request,lease,assertReview)=>{
    const operation=createOrdinaryDraftAttachmentOperation({operationId:request.requestId,method:draftAttachmentRemovalMethod,params:request.params},
     {owner:ordinaryOwner,authorize:fence,assertLease:()=>leaseAssert(lease),assertReview});
    return original.dispatchBoundCode(operation);
   }):undefined,
   readDraftFiles:mutationBinding?.draftFileSelection===true?(params=>original.readOrdinaryDraftFiles(params)):undefined,
   dispatchDraftFileAttach:mutationBinding?.draftFileSelection===true?((request,lease,assertReview)=>{
    const operation=createOrdinaryDraftAttachmentOperation({operationId:request.requestId,method:draftFileAttachMethod,params:request.params},
     {owner:ordinaryOwner,authorize:fence,assertLease:()=>leaseAssert(lease),assertReview});
    return original.dispatchBoundCode(operation);
   }):undefined,
   openDraftImageTransfer:mutationBinding?.draftImageSelection===true?(async()=>{
    const {createNativeFileTransfer}=await import('./native-file-transfer.mjs');
    return createNativeFileTransfer({profileDir:binding.dataDir,generation:binding.generation,
     assertOrdinaryProfile:async()=>{await currentMutation();return true;}});
   }):undefined,
   openConversationTransfer:mutationBinding?(async()=>{
    const {createNativeFileTransfer}=await import('./native-file-transfer.mjs');
    return createNativeFileTransfer({profileDir:binding.dataDir,generation:binding.generation,assertOrdinaryProfile:async()=>{await currentMutation();return true;}});
   }):undefined,
   prepareConversation:mutationBinding?(source=>original.prepareConversationImport(source)):undefined,
   conversationCommand:mutationBinding?((input,guard)=>original.conversationImport(input,guard)):undefined,
   acquireConversation:mutationBinding?(async requestId=>mutationBinding.acquireOperation(Object.freeze({sourceIdentity:admission,generation:binding.generation,scope:'ordinary-code-v1',readEpoch:readBinding.epoch,mutationEpoch:mutationBinding.epoch,requestId,method:'ordinary.conversation.import',params:{},owners:Object.freeze([])}))):undefined,
   leaseImportedImage:mutationBinding?.draftImageSelection===true?((input,assertReview)=>original.leaseOrdinaryImage(ordinaryOwner,input,assertReview)):undefined,
   dispatchDraftImageAttach:mutationBinding?.draftImageSelection===true?((request,lease,assertReview,readImage,imageAnnotation)=>{
    const operation=createOrdinaryDraftAttachmentOperation({operationId:request.requestId,method:draftImageAttachMethod,params:request.params},
     {owner:ordinaryOwner,authorize:fence,assertLease:()=>leaseAssert(lease),assertReview,readImage,imageAnnotation});
    return original.dispatchBoundCode(operation);
   }):undefined,
   readPromptShelf:mutationBinding?((owner,reader)=>original.readCodePromptShelf(owner,reader)):undefined,readDraftImage:mutationBinding?(value=>original.readImage(value)):undefined,
   source:Object.freeze({
    inspectDiscoverySources:(input,readPackages)=>original.inspectDiscoverySources(input,readPackages),readSnapshotOwners:review=>original.readOrdinarySnapshotOwners(review),readChatOwners:()=>original.readOrdinaryChatOwners(),getState:()=>original.getState(),readCapturedOutput:value=>original.readCapturedOutput(value),readCapturedOutputVersion:()=>original.readCapturedOutputVersion(),readOrdinaryDeletionState:only=>original.readOrdinaryDeletionState(only),inspectCheckpoint:value=>original.inspectCheckpoint(value),readFileReview:value=>original.readFileReview(value),inspectContext:value=>original.inspectContext(value),semanticNavigate:(value,options)=>original.semanticNavigate(value,options),inspectProjectActions:value=>original.inspectProjectActions(value),
    inspectFileReview:value=>original.inspectFileReview(value),inspectSourceDiff:value=>original.inspectSourceDiff(value),
    captureOrdinaryProjectActionChecks:()=>original.captureOrdinaryProjectActionChecks(),
    captureOrdinaryProjectChecks:()=>original.captureOrdinaryProjectChecks(),
    inspectRunChanges:value=>original.inspectRunChanges(value),
    prepareRunFeedback:value=>original.prepareRunFeedback(value),
    ordinaryManagedGitSupported:()=>managedGit.available(),readNativePreview:target=>original.readNativePreview(target),readCodeSchedules:()=>original.readCodeSchedules(),readOrdinaryHandoffSnapshot:id=>original.readOrdinaryHandoffSnapshot(id),readOrdinaryNewDraft:id=>original.readOrdinaryNewDraft(id),scheduleRootIdentity,ordinaryMemoriesSupported:()=>original.ordinaryMemoriesSupported(),ordinaryWorkflowsSupported:()=>original.ordinaryWorkflowsSupported(),readCodeDraftRevision:owner=>original.readCodeDraftRevision(owner),readCodeSelection:()=>original.readCodeSelection(),readImportedIdentity:id=>original.readImportedIdentity(id),readChatHistory:value=>original.readChatHistory(value),findChatHistory:value=>original.findChatHistory(value),readHistoryRevision:id=>original.readChatHistoryRevision(id),inspectWorktrees:async value=>{const result=await original.inspectWorktrees(value),storage=path.join(binding.projectsDir,'worktrees'),items=[];for(const row of result.items){const relative=path.relative(storage,row.path),parts=relative.split(path.sep);if(parts.length!==2||!/^[a-f0-9]{64}$/.test(parts[0])||parts[1]!==row.id||path.join(storage,...parts)!==row.path)continue;try{if(await binding.authorizeProject(row.path)!==row.path)continue;}catch{continue;}await binding.assertCurrent();items.push(row);}return {...result,items};},searchCodeChats:value=>original.searchCodeChats(value),searchCodeChatsIndexed:(value,index)=>original.searchCodeChatsIndexed(value,index),readCodeSearchStamp:()=>original.readCodeSearchStamp(),subscribe:fn=>original.subscribe(fn)}),
   assertCurrent:async()=>{await binding.assertCurrent();await readBinding.assertCurrent();await binding.assertCurrent();},authorizeProject:root=>binding.authorizeProject(root),closeSource:drainSource,onClosing:()=>{closing=true;}});
  return Object.freeze({controller,closeSource,ordinaryEndpoint:ordinaryAdapter.endpoint,openWorkReader,openFinance,readFinanceState:financeState.read,requireFinanceBasis:financeState.requireNativeBasis,openSites,openSpaces,openWorkRender,personalAvailable,openPersonal});
 }catch(failure){await drainSource();throw failure;}
}
