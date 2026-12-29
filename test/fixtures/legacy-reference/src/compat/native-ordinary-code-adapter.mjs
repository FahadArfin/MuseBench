import {isFullyReviewedQueueHead} from '../controller/ordinary-queued-plan.mjs';
import {readProjectDiscoveryDeclarations} from './ordinary-project-declarations.mjs';
import {readOrdinaryCapturedOutput} from './ordinary-captured-output.mjs';
import {captureReviewerIntegration,assertReviewerIntegration} from '../controller/ordinary-reviewer.mjs';
import {assertOrdinaryCheck} from '../controller/ordinary-project-checks.mjs';
import {boundedSourceError,captureSourceError,assertSourceError} from '../controller/ordinary-source-error.mjs';
import {captureDeletionReview,assertDeletionReview,assertActivityReview} from '../controller/ordinary-chat-lifecycle.mjs';
import {createOrdinaryDraftContext} from './ordinary-draft-context.mjs';
import {createOrdinarySourceNavigation} from './ordinary-source-navigation.mjs';
import {captureLessonProject,readLessonMessage,assertLessonReview} from '../controller/ordinary-lessons.mjs';
import {createTranscriptReader} from './ordinary-chat-transcript.mjs';
import {captureOrdinaryValidation,assertOrdinaryValidation} from '../controller/ordinary-validation.mjs';
import {captureSnapshotOwners,nativeCodeSnapshot} from './ordinary-code-snapshot.mjs';
import {captureOrdinarySidebar,assertOrdinarySidebar,ordinarySidebarState,hasOrdinaryProjectOrder} from '../controller/ordinary-sidebar.mjs';
// Trusted source composition only. No argv, transport, issuer or process launch.
import {captureOrdinarySideReview} from '../controller/ordinary-side-chat.mjs';
import {captureOrdinaryQueueAddReview} from '../controller/ordinary-queue-add.mjs';
import {importExcerpt} from '../shared/conversation-import.mjs';
import {createHash,randomUUID} from 'node:crypto';
import {utf8Prefix,revision as validateRevision} from '../shared/native-host-protocol.mjs';
import {ORDINARY_CODE_SCOPE,ORDINARY_CODE_METHODS,ORDINARY_CODE_LIMITS as LIMITS,validateOrdinaryCodeRequest,validateOrdinaryCodeResponse,createOrdinaryUnavailableHello,ordinaryCodeUnavailableError} from '../shared/native-ordinary-code-protocol.mjs';
import {createCodePager,codeRecordRevision,projectCodeSnapshot,projectCodeSection,projectCodeProjectsPage,projectCodeTasksPage,projectCodeRead} from './rust-code-projection.mjs';
import {createRustHostAdapter} from './rust-host-adapter.mjs';
import {createOrdinaryDraftImageUpload} from './ordinary-draft-image-upload.mjs';
import {createOrdinaryConversationImport,importPreviewReads,importPreviewMutations} from './ordinary-conversation-import.mjs';
import {isDeepStrictEqual} from 'node:util';
import {captureOrdinaryWorkflowReview,assertOrdinaryWorkflowReview} from '../controller/ordinary-workflow.mjs';
import {captureOrdinaryRunReview,assertOrdinaryRunReview} from '../controller/ordinary-review.mjs';
import {captureOrdinaryPlanReview} from '../controller/ordinary-plan.mjs';
import {draftAttachmentFields,draftAttachmentRemovalMethod,validateDraftAttachmentRemoval,draftFileAttachMethod,draftFileListMethod,validateDraftFileAttach,validateDraftFileList,draftImageAttachMethod} from '../shared/ordinary-draft-attachment.mjs';

export const ORDINARY_READ_METHODS=Object.freeze(['code.activity.read','hello','code.snapshot','code.projects.page','code.tasks.page','code.task.read','history.read','messageText.read','state.ack','shutdown','code.history.find','code.chats.search','code.worktrees.read','code.output.read','code.review.run','code.review.diff','code.review.file','code.review.feedback','code.review.checkpoint','code.review.filePage','code.context.inspect','code.source.navigate','code.actions.read','code.image.read','code.discovery.inspect',...importPreviewReads]);
const queueMutations=new Set(['code.queue.send','code.queue.enabled','code.queue.move','code.queue.beginEdit','code.queue.edit','code.queue.remove','code.queue.pause']);
const promptMutations=new Set(['code.prompts.park','code.prompts.restore','code.prompts.remove']);
const sameOwner=(a,b)=>!!a&&!!b&&a.projectId===b.projectId&&a.taskId===b.taskId;
const error=(code,message)=>Object.assign(Error(message),{code});
const safeError=value=>{const code=['invalid','stale','conflict','unavailable','unknown','capacity','denied'].includes(value?.code)?value.code:'unknown';return{code,message:{invalid:'Invalid ordinary read request.',stale:'Ordinary read owner, selection or content changed.',conflict:'Ordinary read state changed.',unavailable:'Ordinary read owner is unavailable.',unknown:'Ordinary read or cleanup is unconfirmed; retain ownership.',capacity:'Ordinary read capacity exceeded.',denied:'Ordinary read denied.'}[code]};};
const pick=(value,keys)=>Object.fromEntries(keys.filter(k=>value?.[k]!==undefined).map(k=>[k,structuredClone(value[k])]));
const hash=value=>createHash('sha256').update(value).digest('hex');
const bytes=value=>Buffer.byteLength(JSON.stringify(value));
const freeze=value=>{if(value&&typeof value==='object'){for(const child of Object.values(value))freeze(child);Object.freeze(value);}return value;};
const withoutModel=value=>{if(value&&typeof value==='object'){if(value.runOptions)delete value.runOptions.model;for(const child of Object.values(value))withoutModel(child);}return value;};
function runtime(value){
 const result=pick(value,['status','reason','sdkVersion','hostVersion','sessionId','nativeSessionId','permissionVerified','cleanup','transport','fullAccess','effectiveFullAccess','effectiveShellEnabled','shellEnabled','shellUnavailableReason','turnId','rootTurnId','inputAccepted','runId','planning','operationBusy','foregroundActive','childrenBusy','childWorkPending','sessionSeeded','durableSessions','imagesSupported','modelsSupported','hooksSupported','questionsSupported','steeringSupported','childControlsSupported','compactionSupported','interactiveAvailable','workspaceTools']);
 result.scope=ORDINARY_CODE_SCOPE;result.liveVerified=value?.liveVerified===true;
 result.runOptions=pick(value?.runOptions,['budget','reasoning','approval']);
 result.children={items:(value?.children?.items??[]).map(row=>({...pick(row,['actions','itemId','turnId','kind','revision','status','controlStatus','objective','label','fallbackText','truncated','controlsUnavailable','childSessionId']),children:(row.children??[]).map(child=>pick(child,['childId','attempt','status','terminal','label','failureReason'])),result:pick(row.result,['summary','text','errorKind'])})),truncated:value?.children?.truncated===true};
 if(value?.pending){const p=value.pending;result.pending={...pick(p,['kind','sessionId','approvalId','userInputId','turnId','revision','title','description']),availableChoices:(p.availableChoices??[]).map(row=>pick(row,['label','description','choiceId','scope','decision','decisionToken'])),questions:(p.questions??[]).map(q=>({...pick(q,['id','header','question']),options:(q.options??[]).map(o=>pick(o,['label','description'])),selection:pick(q.selection,['mode','minSelections','maxSelections'])}))};}
 return result;
}

export function createNativeOrdinaryCodeAdapter({registerProjectDirectory,resolveProjectDirectory,source,generation,assertCurrent,authorizeProject,closeSource,onClosing,readMethods=ORDINARY_READ_METHODS,mutationMethods=[],assertMutation,dispatchMutation,dispatchDraftAttachmentRemoval,readDraftFiles,dispatchDraftFileAttach,openDraftImageTransfer,dispatchDraftImageAttach,leaseImportedImage,openConversationTransfer,prepareConversation,conversationCommand,acquireConversation,readPromptShelf,readDraftImage,acquireOperation,assertOperation,commitResponse,releaseOperation,now=Date.now}){
 let revision=0n,closing=false,closed=false,closePromise,lastRead=null,acknowledged=0n,inFlight=null,pendingInvalidation=null,sentAt=0,publication=null,retainedBytes=0;
 const seen=new Set(),pending=new Set(),releases=new Set(),listeners=new Set(),content=new Map(),bodies=new Map(),promptReviews=new Map(),promptRows=new Map(),shelfReads=new Map();let contextReview=null,handoffTarget=null,handoffSource=null,newDraftReview=null,outputReview=null,draftContextReview=null;let reviewerIntegration=null,releaseUnknown=false,mutationUnknown=false,projectReview=null,memoriesReview=null,queueReview=null,queueAddReview=null,workflowReview=null,sideReview=null;
 const importedReviews=new Map(),importedCursors=new Map(),importedTextCursors=new Map(),importedExcerptCursors=new Map();let importedQuery=null,openedImport=null,worktreeReview=null,planReview=null,runReview=null,sidebarReview=null,validationReview=null,checkReview=null,workStopReview=null,checkpointReview=null,taskFileReview=null,taskDiffReview=null,lessonProject=null,lessonMessage=null,deletionReview=null,deletionHistory=null,activityReview=null,sourceErrorReview=null,actionReview=null,previewReview=null;
 let attachmentReview=null,draftFileReview=null,draftFileListSequence=0,latestDraftFileList=0,imageReview=null,imageSession=null,imageBusy=false,imageEpoch=0,imageTimer=null;
 function clearImage(){imageEpoch++;clearTimeout(imageTimer);imageTimer=null;if(imageSession)imageSession.data.fill(0);imageSession=null;}
 const draftContext=createOrdinaryDraftContext({source,readPromptShelf,review:()=>draftContextReview,async check(binding){await current();await assertMutation();await authorize(source.getState(),[binding.owner.projectId]);const selected=source.readCodeSelection(),project=source.getState().projects.find(row=>row.id===binding.owner.projectId);if(String(revision)!==binding.epoch||selected.selection!==binding.selection||!sameOwner(selected.target,binding.owner)||project?.root!==binding.root)throw error('stale','The saved draft owner changed.');}});
 const sourceNavigation=createOrdinarySourceNavigation({source,async check(binding){await current();await authorize(source.getState(),[binding.owner.projectId]);const selected=source.readCodeSelection(),project=source.getState().projects.find(p=>p.id===binding.owner.projectId);if(String(revision)!==binding.epoch||selected.selection!==binding.selection||!sameOwner(selected.target,binding.owner)||project?.root!==binding.root)throw error('stale','Local source owner changed.');},reviewedFile(file,binding){const review=draftFileReview;return !!review&&review.stamp===revision&&sameOwner(review.owner,binding.owner)&&review.selection===binding.selection&&source.readCodeDraftRevision(review.owner)===review.draftRevision&&review.rows.some(row=>row.path===file.path&&row.hash===file.hash);}});
 const pager=createCodePager({generation,projectRecord:(row,binding)=>projectContent(row,binding)});
 const legacy=createRustHostAdapter({generation,controller:{getState:source.getState,readChatHistory:source.readChatHistory,subscribe:source.subscribe,close:async()=>{}}});
 const conversationOwner=typeof openConversationTransfer==='function'&&typeof prepareConversation==='function'&&typeof conversationCommand==='function'&&[acquireConversation,assertMutation,assertOperation,commitResponse,releaseOperation].every(fn=>typeof fn==='function')
  ?createOrdinaryConversationImport({generation,source,openTransfer:openConversationTransfer,assertCurrent:async()=>{await current();await assertMutation();},prepare:prepareConversation,command:conversationCommand,acquire:acquireConversation,assertLease:assertOperation,commit:commitResponse,release:scheduleLeaseRelease,forgetPreview(token){
    for(const [key,entry] of content)if(entry.previewToken===token){content.delete(key);retainedBytes-=Buffer.byteLength(entry.text);}
   }}):null;
 const imageReadAvailable=mutationMethods.includes('code.prompts.read')&&[assertMutation,readDraftImage,readPromptShelf,source.readCodeDraftRevision].every(fn=>typeof fn==='function');
 const publicImageImport=[openDraftImageTransfer,dispatchDraftImageAttach,leaseImportedImage,assertMutation,acquireOperation,assertOperation,commitResponse,releaseOperation].every(fn=>typeof fn==='function');
 const permitted=new Set([...readMethods.filter(method=>ORDINARY_READ_METHODS.includes(method)&&(method!=='code.image.read'||imageReadAvailable)&&(method!=='code.discovery.inspect'||typeof source.inspectDiscoverySources==='function')&&(conversationOwner||!importPreviewReads.includes(method))),...mutationMethods.filter(method=>(method!=='code.image.import'||publicImageImport)&&(!importPreviewMutations.includes(method)||conversationOwner&&typeof acquireOperation==='function'))]);const capability=createOrdinaryUnavailableHello(generation);capability.methods=[...permitted];capability.capabilities.methods=[...permitted];for(const method of permitted)capability.capabilities.availability[method]={available:true};freeze(capability);
 const base=request=>({protocol:2,generation,kind:'response',requestId:request.requestId,method:request.method});
 const respond=(request,result,isError=false)=>validateOrdinaryCodeResponse({...base(request),[isError?'error':'result']:result},generation,ORDINARY_CODE_SCOPE);
 const stop=()=>{if(closing||closed)throw error('unavailable','Ordinary endpoint is closing.');};
 async function current(){stop();await assertCurrent();stop();}
 async function authorize(state,ids){
  const before=revision;
  for(const id of new Set(ids)){const project=state.projects.find(row=>row.id===id);if(!project)throw error('stale','Unknown project owner.');if(await authorizeProject(project.root)!==project.root)throw error('stale','Project changed.');await current();}
  if(before!==revision)throw error('stale','Source changed during owner check.');
 }
 function taskOwner(state,id){const task=state.tasks.find(row=>row.id===id);if(!task)throw error('stale','Unknown task owner.');return{projectId:task.projectId,taskId:task.id};}
 function retain(map,key,value,size){if(map.has(key)){map.set(key,value);return;}if(content.size+bodies.size+promptReviews.size+shelfReads.size>=LIMITS.contentEntries||retainedBytes+size>LIMITS.contentBytes)throw error('capacity','Retained content capacity.');map.set(key,value);retainedBytes+=size;}
 // Handles identify an exact reviewed row payload within this endpoint. An
 // unchanged row keeps its handle; a changed/replaced row never reuses one.
 function shelfValue(method,shelf,owner){
  if(!Array.isArray(shelf.entries)||typeof shelf.draftRevision!=='string')throw error('unknown','Incomplete shelf postimage.');
  const projected=projectCodeRead(method,shelf),ownerKey=JSON.stringify(owner),active=new Set();
  for(let index=0;index<shelf.entries.length;index++){
   const row=shelf.entries[index],key=JSON.stringify([owner,row.id]),signature=JSON.stringify(row.draft);active.add(key);
   let handle=promptRows.get(key);const retained=handle&&promptReviews.get(handle);
   if(!retained||retained.signature!==signature){
    handle='ordinary-prompt-'+randomUUID();
    retain(promptReviews,handle,freeze({owner:structuredClone(owner),id:row.id,draft:structuredClone(row.draft),signature}),Buffer.byteLength(signature)+Buffer.byteLength(key)+256);
    promptRows.set(key,handle);
   }
   projected.entries[index].id=handle;
  }
  for(const [key,handle] of promptRows){const row=promptReviews.get(handle);if(sameOwner(row?.owner,owner)&&!active.has(key))promptRows.delete(key);}
  const selection=source.readCodeSelection();
  retain(shelfReads,ownerKey,freeze({owner:structuredClone(owner),draftRevision:shelf.draftRevision,selection:selection.selection,target:structuredClone(selection.target)}),Buffer.byteLength(ownerKey)+256);
  return{...projected,draftRevision:shelf.draftRevision};
 }
 function promptReview(request){
  const owner={projectId:request.params.projectId,taskId:request.params.taskId},read=shelfReads.get(JSON.stringify(owner));
  if(!read||!sameOwner(read.target,owner))throw error('stale','Review the selected shelf before changing it.');
  let row;
  if(request.method!=='code.prompts.park'){
   row=promptReviews.get(request.params.id);
   if(!row||!sameOwner(row.owner,owner)||promptRows.get(JSON.stringify([owner,row.id]))!==request.params.id)throw error('stale','Unissued or replaced prompt review.');
  }
  return freeze({owner:structuredClone(owner),draftRevision:read.draftRevision,selection:read.selection,...(row?{id:row.id,draft:structuredClone(row.draft)}:{})});
 }
 function issueHistory(kind,legacyToken,owner,extra={}){
  const identity=codeRecordRevision({kind,legacyToken,owner,revision:String(revision),...extra});
  const key=pager.seal({kind,identity,revision:String(revision)}),entry={kind,legacyToken,owner,revision,...extra};
  retain(bodies,key,entry,Buffer.byteLength(key)+Buffer.byteLength(legacyToken??'')+bytes(extra)+128);return key;
 }
 function contentRef(value,binding){
  const encoding=typeof value==='string'?'utf8':'json',text=encoding==='utf8'?value:JSON.stringify(value),digest=hash(text),key=codeRecordRevision({binding,digest,revision:String(revision)});
  retain(content,key,{text,encoding,hash:digest,owner:binding.owner??null,admission:binding.admission??'read',previewToken:binding.previewToken,revision},Buffer.byteLength(text));
  return{kind:'contentRef',bodyRef:'code-content:'+pager.seal({key,hash:digest}),encoding,bytes:Buffer.byteLength(text),characters:text.length,hash:digest,...(Array.isArray(value)?{records:value.length}:{})};
 }
 function projectContent(value,binding={owner:null,query:'ordinary-response',revision:String(revision)}){
  if(typeof value==='string')return Buffer.byteLength(value)>16*1024?contentRef(value,binding):value;
  if(Array.isArray(value))return value.length>100?contentRef(value,binding):value.map(row=>projectContent(row,binding));
  if(value&&typeof value==='object'){if(value.kind==='contentRef')return value;const result=Object.fromEntries(Object.entries(value).map(([key,row])=>[key,key==='methods'&&Array.isArray(row)&&row.every(m=>ORDINARY_CODE_METHODS.includes(m))?row:projectContent(row,binding)]));return bytes(result)>LIMITS.pageBytes-2048?contentRef(value,binding):result;}
  return value;
 }
 function publish(value){sentAt=now();inFlight=value;for(const listener of listeners)try{listener(value);}catch{listeners.delete(listener);}}
 function schedulePublication(retry=false){
  if(publication||closing||closed)return publication;
  let admitted=false;
  publication=(async()=>{try{await current();admitted=true;if(retry&&inFlight&&now()-sentAt>=2000){const latest=pendingInvalidation??inFlight;pendingInvalidation=null;publish({...latest,resync:true});}else if(!inFlight&&pendingInvalidation){const latest=pendingInvalidation;pendingInvalidation=null;publish(latest);}}catch{/* Revocation stops publication; source cleanup remains available. */}})().finally(()=>{publication=null;if(admitted&&!inFlight&&pendingInvalidation)schedulePublication();});
  return publication;
 }
 function invalidate(state){
  clearImage();imageReview=null;attachmentReview=null;draftFileReview=null;draftContextReview=null;sourceNavigation.clear();
  importedReviews.clear();importedCursors.clear();importedTextCursors.clear();importedExcerptCursors.clear();openedImport=null;actionReview=null;
  if(closing||closed)return;if(revision===18446744073709551615n){closing=true;return;}revision++;
  const ids=(state.tasks??[]).map(row=>row.id);pendingInvalidation={revision:String(revision),changedTaskIds:ids.slice(0,100),resync:ids.length>100||!!pendingInvalidation||!!inFlight};schedulePublication();
 }
 const off=source.subscribe(invalidate);
 function ack({revision:value}){
  const n=BigInt(value);if(n<=acknowledged)return{acknowledgedRevision:String(acknowledged)};
  if(n!==BigInt(inFlight?.revision??'-1')&&(lastRead!==n||inFlight&&n<BigInt(inFlight.revision)))throw error('invalid','Ack does not match read state.');
  acknowledged=n;inFlight=null;if(pendingInvalidation&&BigInt(pendingInvalidation.revision)<=n)pendingInvalidation=null;schedulePublication();return{acknowledgedRevision:String(n)};
 }
 async function readNativeHistory(taskId,reader,params){
  if(!reader||!source.readHistoryRevision)return null;
  let stamp;
  try{stamp=source.readHistoryRevision(taskId);}catch{return null;}
  if(stamp?.status!=='current'||stamp.taskId!==taskId)return null;
  const result=await reader(params);
  const after=source.readHistoryRevision(taskId);
  if(after.status!=='current'||after.taskId!==taskId||after.taskRevision!==stamp.taskRevision||
     after.databaseEpoch!==stamp.databaseEpoch||after.storeGeneration!==stamp.storeGeneration)throw error('stale','History changed during the read.');
  return result;
 }
 const chatOwners=()=>source.readChatOwners?source.readChatOwners():source.getState();
 async function read(request,proof,nativeHistory){
  await current();const p=request.params,start=revision;let value,owner=null,historyCursor=null,contextMessageId=null;
  if(request.method==='hello')return capability;
  if(request.method==='state.ack')return ack(p);
  const nativeSnapshot=request.method==='code.snapshot'&&nativeHistory&&source.readSnapshotOwners;
  const state=nativeSnapshot?source.readSnapshotOwners():['code.history.find','code.chats.search','history.read','messageText.read'].includes(request.method)?chatOwners():source.getState();
  if(request.method==='code.image.read'){
   const staged=await imageUpload?.readPending(p);
   if(staged){proof.assertPreview=staged.assertPreview;return staged.value;}
   const review=imageReview;
   if(!review||review.owner.projectId!==p.projectId||mutationUnknown)throw error('unavailable','Review the selected draft first.');
   const matchesImage=row=>row&&row.id===p.image.id&&row.name===p.image.name&&row.bytes===p.image.bytes
    &&row.mime===p.image.mime&&(!p.image.annotation||isDeepStrictEqual(row.annotation,p.image.annotation));
   let index=review.images.findIndex(matchesImage);
   const sourceRequested=index<0;
   if(sourceRequested)index=review.images.findIndex(row=>matchesImage(row.annotation?.source));
   const project=state.projects.find(row=>row.id===p.projectId);
   if(index<0||!project)throw error('unavailable','Image absent from the selected draft.');
   const binding={kind:'draft-image',projectId:p.projectId,imageId:p.image.id,index};
   const offset=p.cursor?pager.open(p.cursor,{...binding,epoch:imageEpoch}).offset:0;
   proof.imageRead=review;proof.selection=review.selection;proof.owner=review.owner;proof.roots=[[project.id,project.root]];
   return readDraftImagePage({...review.owner,selection:review.selection,draftRevision:review.draftRevision,index,imageId:review.images[index].id,offset,...(sourceRequested?{source:true}:{})},binding);
  }
  if(request.method==='code.discovery.inspect'){
   const selected=source.readCodeSelection(),owner=taskOwner(state,p.taskId);
   const project=state.projects.find(row=>row.id===owner.projectId);
   if(!project||!sameOwner(owner,selected.target))throw error('stale','Select the original chat.');
   proof.owner=owner;proof.selection=selected.selection;proof.roots=[[project.id,project.root]];
   await authorize(state,[project.id]);
   let packageSnapshot;
   const readPackages=nativeHistory?()=>packageSnapshot??=nativeHistory():undefined;
   const inspect=async()=>{
    const latest=source.readCodeSelection();
    if(start!==revision||latest.selection!==selected.selection||!sameOwner(latest.target,owner))throw error('stale','Discovery selection changed.');
    let snapshot;
    try{snapshot=await source.inspectDiscoverySources(p,readPackages);}catch{throw error('unavailable','Discovery inputs are unavailable.');}
    if(snapshot.ownerId!==p.taskId||snapshot.root!==project.root)throw error('stale','Discovery owner changed.');
    return projectCodeRead(request.method,snapshot);
   };
   const catalog=await inspect();
   if(start!==revision)throw error('stale','Discovery selection changed.');
   proof.verifyDiscovery=async()=>{if(!isDeepStrictEqual(catalog,await inspect()))throw error('stale','Discovery catalog changed.');};
   return catalog;
  }
  if(importPreviewReads.includes(request.method)){
   if(mutationUnknown)throw error('unavailable','Conversation import unavailable.');
   const preview=await conversationOwner.read(request.method,p);
   if(start!==revision)throw error('stale','Source changed during preview.');
   proof.assertPreview=preview.assertPreview;
   return preview.value;
  }
  if(request.method==='code.prompts.read'){
   await assertMutation();const owner=p.taskId===null?{projectId:p.projectId,taskId:null}:taskOwner(state,p.taskId);if(owner.projectId!==p.projectId)throw error('stale','Shelf owner mismatch.');
   const root=state.projects.find(row=>row.id===owner.projectId)?.root;await authorize(state,[owner.projectId]);const shelf=await readPromptShelf(owner,nativeHistory);
   await current();await assertMutation();let latest=source.getState();if(!root||latest.projects.find(row=>row.id===owner.projectId)?.root!==root||owner.taskId!==null&&!latest.tasks.some(row=>row.id===owner.taskId&&row.projectId===owner.projectId)||start!==revision)throw error('stale','Shelf owner changed.');
   await authorize(latest,[owner.projectId]);await assertMutation();stop();latest=source.getState();if(latest.projects.find(row=>row.id===owner.projectId)?.root!==root||owner.taskId!==null&&!latest.tasks.some(row=>row.id===owner.taskId&&row.projectId===owner.projectId)||start!==revision)throw error('stale','Shelf owner changed.');
   const selectedQueue=source.readCodeSelection();proof.draftForAction=sameOwner(selectedQueue.target,owner)?captureOrdinaryQueueAddReview(latest,owner,selectedQueue.selection,shelf.draftRevision):null;if(proof.draftForAction)proof.draftForAction.revision=revision;
   value=shelfValue('code.prompts.read',shelf,owner);const result=projectContent(value,{owner,query:'code.prompts.read',admission:'mutation',revision:String(revision)});
   if(typeof dispatchDraftAttachmentRemoval==='function'){
    const selected=source.readCodeSelection();
    if(result?.draft&&shelf.draft&&sameOwner(selected.target,owner)){
     const counts=Object.fromEntries(Object.values(draftAttachmentFields).map(field=>{
      const projected=result.draft[field],original=shelf.draft[field];
      return [field,Array.isArray(projected)&&Array.isArray(original)&&projected.length===original.length?projected.length:0];
     }));
     proof.attachmentReview=freeze({owner:structuredClone(owner),selection:selected.selection,draftRevision:shelf.draftRevision,counts,revision});
    }
   }
   if(sameOwner(source.readCodeSelection().target,owner))draftContextReview=shelf.draft?freeze({owner:structuredClone(owner),selection:source.readCodeSelection().selection,draftRevision:shelf.draftRevision,draft:structuredClone(shelf.draft),epoch:String(revision)}):null;
   const selectedDraft=source.readCodeSelection();
   if(owner.taskId===null&&selectedDraft.target?.projectId===owner.projectId&&selectedDraft.target.taskId!==null){
    const projected=projectCodeRead('code.prompts.read',shelf).draft;
    newDraftReview=result?.draft&&isDeepStrictEqual(result.draft,projected)?{owner:structuredClone(owner),selection:selectedDraft.selection,target:structuredClone(selectedDraft.target),draftRevision:shelf.draftRevision}:null;
   }else if(sameOwner(selectedDraft.target,owner)){
    handoffSource=typeof result?.draft?.text==='string'&&result.draft.text===shelf.draft?.text?{owner:structuredClone(owner),selection:selectedDraft.selection,draftRevision:shelf.draftRevision,text:result.draft.text}:null;
   }
   clearImage();imageReview=null;proof.imageReview=Array.isArray(result?.draft?.images)&&Array.isArray(shelf.draft?.images)&&sameOwner(source.readCodeSelection().target,owner)?{owner:structuredClone(owner),selection:source.readCodeSelection().selection,draftRevision:shelf.draftRevision,draft:JSON.stringify(shelf.draft),images:structuredClone(result.draft.images),revision}:null;
   return result;
  }
  if(request.method==='code.snapshot'||request.method==='code.projects.page')await authorize(state,state.projects.map(row=>row.id));
  else if(request.method==='code.tasks.page')await authorize(state,p.projectId?[p.projectId]:state.projects.map(row=>row.id));
  else if(request.method==='code.task.read'){owner=taskOwner(state,p.target.taskId);if(owner.projectId!==p.target.projectId||state.task?.id!==owner.taskId||state.activeProject?.id!==owner.projectId)throw error('stale','Target owner mismatch.');await authorize(state,[owner.projectId]);}
  else if(['code.context.inspect','code.source.navigate'].includes(request.method)){
   const selected=source.readCodeSelection();owner=selected.target;if(!owner||owner.projectId!==p.projectId||owner.taskId===null)throw error('stale','Select the original project chat.');
   const project=state.projects.find(row=>row.id===owner.projectId);if(!project)throw error('stale','Project unavailable.');proof.roots=[[project.id,project.root]];proof.owner=owner;proof.selection=selected.selection;
   const binding={owner:structuredClone(owner),selection:selected.selection,epoch:String(start),root:project.root,key:JSON.stringify([owner,selected.selection,String(start),project.root])};
   let inspected;
   if(request.method==='code.context.inspect'&&Object.hasOwn(p,'annotations')){
    const fileShape=p.text===''&&p.annotations.length===0&&p.files.length===1;
    if(draftContext.matches(p,binding)){inspected=await draftContext.inspect(p,binding);proof.draftContext=true;}
    else if(fileShape)inspected=await sourceNavigation.inspect(p,binding);
    else throw error('stale','Review the selected saved draft first.');
    if(fileShape&&!inspected.commit){try{const file=await sourceNavigation.inspect(p,binding);inspected={...inspected,commit:file.commit};}catch(error){if(error?.code!=='unavailable')throw error;/* A separate reviewed-file capability is optional. */}}
   }else inspected=await (request.method==='code.context.inspect'?sourceNavigation.inspect(p,binding):sourceNavigation.navigate(p,binding));
   value=projectCodeRead(request.method,inspected.value);if(inspected.commit)proof.sourceNavigation=inspected.commit;
  }
  else if(request.method==='code.output.read'){
   const selected=source.readCodeSelection();owner=taskOwner(state,p.taskId);if(!sameOwner(selected.target,owner))throw error('stale','Select the original output chat.');proof.roots=state.projects.filter(row=>row.id===owner.projectId).map(row=>[row.id,row.root]);proof.owner=owner;proof.selection=selected.selection;
   await authorize(state,[owner.projectId]);if(typeof source.readCapturedOutputVersion!=='function'||typeof source.readCapturedOutput!=='function')throw error('unavailable','Original output reader unavailable.');
   const version=source.readCapturedOutputVersion(),review=outputReview;
   if(p.id&&(!review||review.version!==version||review.revision!==start||review.selection!==selected.selection||!sameOwner(review.owner,owner)||!review.items.some(row=>row.id===p.id)))throw error('stale','Review the selected chat retained output index first.');
   value=readOrdinaryCapturedOutput(source.readCapturedOutput,p);await current();await authorize(source.getState(),[owner.projectId]);
   if(source.readCapturedOutputVersion()!==version||p.id&&!isDeepStrictEqual(review.items,value.items))throw error('stale','Retained output changed. Reload its index.');
   proof.output={owner:structuredClone(owner),selection:selected.selection,revision:start,version,items:structuredClone(value.items),index:!p.id};
  }
  else if(request.method==='code.actions.read'){
   owner=taskOwner(state,p.taskId);const selected=source.readCodeSelection();
   if(owner.projectId!==p.projectId||!sameOwner(selected.target,owner))throw error('stale','Select the original project and chat first.');
   proof.roots=[[owner.projectId,state.projects.find(row=>row.id===owner.projectId)?.root]];proof.selection=selected.selection;proof.owner=owner;await authorize(state,[owner.projectId]);
   value=projectCodeRead(request.method,await source.inspectProjectActions({projectId:p.projectId,taskId:p.taskId}));
   let checkPlan=null;if(typeof source.captureOrdinaryProjectActionChecks==='function')try{checkPlan=await source.captureOrdinaryProjectActionChecks();}catch{}const project=state.projects.find(row=>row.id===owner.projectId);proof.projectActions={owner,selection:selected.selection,projectId:p.projectId,taskId:p.taskId,source:structuredClone(value),revision:start,checkPlan,checkSource:{root:project.root,scripts:structuredClone(project.scripts??{}),validationScripts:structuredClone(project.validationScripts),taskRevision:state.task?.revision}};
  }
  else if(['code.review.run','code.review.diff','code.review.file','code.review.feedback','code.review.checkpoint','code.review.filePage'].includes(request.method)){
   const selected=source.readCodeSelection();owner=taskOwner(state,p.taskId);
   if(!sameOwner(selected.target,owner))throw error('stale','Select the original capture owner first.');
   proof.roots=state.projects.filter(row=>row.id===owner.projectId).map(row=>[row.id,row.root]);proof.owner=owner;proof.selection=selected.selection;
   await authorize(state,[owner.projectId]);
   let inspected;
   if(request.method==='code.review.feedback'){
    const stamp=runReview,review=stamp&&{...stamp,assertCurrent:()=>runReview===stamp&&revision===stamp.revision};
    const latest=await source.inspectRunChanges({taskId:p.taskId,runId:p.runId});
    assertOrdinaryRunReview(p,review,source.readCodeSelection(),latest);
    inspected={...await source.prepareRunFeedback(p),taskId:p.taskId,runId:p.runId,revision:p.revision,path:p.path};
    assertOrdinaryRunReview(p,review,source.readCodeSelection(),await source.inspectRunChanges({taskId:p.taskId,runId:p.runId}));
   }else if(request.method==='code.review.checkpoint'){inspected=await source.inspectCheckpoint(p);checkpointReview={owner:structuredClone(owner),selection:selected.selection,revision,id:p.id,sourceRevision:inspected.revision,files:structuredClone(inspected.files),progress:new Map()};}
   else if(request.method==='code.review.diff'){const review=taskDiffReview,row=review?.rows.find(f=>f.path===p.path&&f.revision===p.revision&&(f.beforeHash??null)===p.beforeHash&&(f.afterHash??null)===p.afterHash);if(p.checkpointId||!row||review.revision!==revision||review.selection!==selected.selection||!sameOwner(review.owner,owner))throw error('stale','Review this exact selected task file first.');inspected=await source.inspectSourceDiff(p);if(taskDiffReview!==review)throw error('stale','Selected task review changed.');}
   else if(request.method==='code.review.filePage'&&p.scope!=='checkpoint'){const review=taskFileReview,row=review?.rows.find(f=>f.path===p.path);if(!review||!row||review.revision!==revision||review.selection!==selected.selection||!sameOwner(review.owner,owner)||p.scope!==review.scope||p.runId!==review.runId||p.revision!==review.sourceRevision)throw error('stale','Review this exact selected file first.');const prior=review.progress.get(p.path);if(p.cursor!==undefined&&(!prior||prior.done||prior.next!==p.cursor))throw error('stale','Read file pages in order.');const check=async()=>{const latest=await source.inspectFileReview({taskId:p.taskId,scope:review.scope,...(review.runId?{runId:review.runId}:{})}),current=latest.files.find(f=>f.path===p.path);if(latest.revision!==review.sourceRevision||!current||(current.beforeHash??null)!==(row.beforeHash??null)||(current.afterHash??null)!==(row.afterHash??null))throw error('stale','Reviewed file changed.');};await check();inspected=await source.readFileReview(p);await check();if(taskFileReview!==review)throw error('stale','File review changed.');proof.filePage={review,path:p.path,next:inspected.nextCursor??null,done:!inspected.nextCursor,status:inspected.status};}
   else if(request.method==='code.review.filePage'){const review=checkpointReview;if(p.scope!=='checkpoint'||!review||review.revision!==revision||review.selection!==selected.selection||!sameOwner(review.owner,owner)||p.checkpointId!==review.id||p.revision!==review.sourceRevision||!review.files.some(f=>f.path===p.path&&f.restorable===true&&(f.beforeHash||f.afterHash)))throw error('stale','Review this exact checkpoint file first.');const prior=review.progress.get(p.path);if(p.cursor!==undefined&&(!prior||prior.done||prior.next!==p.cursor))throw error('stale','Read checkpoint pages in order.');const expected=review.files.find(f=>f.path===p.path);const same=async()=>{const latest=await source.inspectCheckpoint({taskId:p.taskId,id:p.checkpointId}),file=latest.files.find(f=>f.path===p.path);if(latest.revision!==review.sourceRevision||!file||file.beforeHash!==expected.beforeHash||file.afterHash!==expected.afterHash||file.restorable!==true)throw error('stale','Reviewed checkpoint file changed.');};await same();inspected=await source.readFileReview(p);await same();if(checkpointReview!==review)throw error('stale','Checkpoint review changed.');if(inspected.status==='complete')proof.checkpointFilePage={review,path:p.path,next:inspected.nextCursor??null,done:!inspected.nextCursor};}
   else if(request.method==='code.review.file'){inspected=await source.inspectFileReview(p);proof.fileReview={owner:structuredClone(owner),selection:selected.selection,revision,scope:p.scope,runId:p.runId,sourceRevision:inspected.revision,rows:structuredClone(inspected.files),progress:new Map()};}
   else{inspected=await source.inspectRunChanges(p);proof.run=inspected;}
   value=projectCodeRead(request.method,inspected);await current();await authorize(source.getState(),[owner.projectId]);
   if(start!==revision||source.readCodeSelection().selection!==selected.selection||!sameOwner(source.readCodeSelection().target,owner))throw error('stale','Captured review owner changed.');
  }
  else if(request.method==='code.worktrees.read'){
   const selected=source.readCodeSelection();if(selected.target?.projectId!==p.projectId)throw error('stale','Select the project first.');
   const project=state.projects.find(row=>row.id===p.projectId);if(!project)throw error('stale','Project unavailable.');
   proof.roots=[[project.id,project.root]];proof.selection=selected.selection;proof.owner=selected.target;await authorize(state,[project.id]);
   const inspected=await source.inspectWorktrees({projectId:p.projectId});await current();
   if(start!==revision||source.readCodeSelection().selection!==selected.selection)throw error('stale','Worktree owner changed.');
   value=projectCodeRead(request.method,inspected);proof.worktree={projectId:project.id,owner:structuredClone(selected.target),selection:selected.selection,revision:start,items:structuredClone(inspected.items),head:inspected.head,branch:inspected.branch,dirty:inspected.dirty,commonRoot:inspected.commonRoot};
  }
  else if(request.method==='code.history.find'){
   owner=taskOwner(state,p.taskId);if(owner.projectId!==p.projectId||!sameOwner(source.readCodeSelection().target,owner))throw error('stale','Find owner changed.');
   const selection=source.readCodeSelection().selection;proof.roots=state.projects.filter(row=>row.id===owner.projectId).map(row=>[row.id,row.root]);proof.selection=selection;proof.owner=owner;await authorize(state,[owner.projectId]);
   if(p.cursor){const key='find:'+codeRecordRevision({owner,query:p.query,cursor:p.cursor,revision:String(start)});if(bodies.get(key)?.kind!=='find-cursor')throw error('stale','Unissued find cursor.');}
   const nativeResult=await readNativeHistory(p.taskId,nativeHistory);
   value=projectCodeRead(request.method,nativeResult??await source.findChatHistory(p));await current();await authorize(chatOwners(),[owner.projectId]);
   if(start!==revision||source.readCodeSelection().selection!==selection||!sameOwner(source.readCodeSelection().target,owner))throw error('stale','Find selection changed.');
   if(value.hit){const cursor={messageId:value.hit.messageId,offset:value.hit.offset},key='find:'+codeRecordRevision({owner,query:p.query,cursor,revision:String(start)});retain(bodies,key,{kind:'find-cursor'},Buffer.byteLength(key)+128);
    const contextKey='context:'+value.hit.messageId;retain(bodies,contextKey,{kind:'history-context',owner,revision,selection,messageId:value.hit.messageId},Buffer.byteLength(contextKey)+256);}
  }
  else if(request.method==='code.chats.search'){
   const ids=state.projects.map(row=>row.id),roots=state.projects.map(row=>[row.id,row.root]);proof.roots=roots;proof.allRoots=true;await authorize(state,ids);
   const search={query:p.query,includeArchived:p.includeArchived};
   let index=null,indexStamp=null;
   if(nativeHistory&&source.readCodeSearchStamp&&source.searchCodeChatsIndexed){
    const tasks=state.tasks.filter(t=>p.includeArchived||!t.archived).map(t=>[t.id,t.projectId]);
    if(tasks.length<=1000&&bytes(tasks)<=192*1024){
     const stamp=source.readCodeSearchStamp();
     if(stamp){
      index=await nativeHistory({tasks});
      if(!isDeepStrictEqual(stamp,source.readCodeSearchStamp()))throw error('stale','Saved chats changed during search.');
      if(index)indexStamp=stamp;
     }
    }
   }
   const rows=projectCodeRead(request.method,index?source.searchCodeChatsIndexed(search,index):await source.searchCodeChats(search));
   if(!Array.isArray(rows))throw error('unknown','Invalid search result.');let size=0;for(const row of rows){size+=bytes(row);if(size>LIMITS.contentBytes)throw error('capacity','Search snapshot capacity.');}
   await current();const latest=chatOwners();if(JSON.stringify(latest.projects.map(row=>[row.id,row.root]))!==JSON.stringify(roots))throw error('stale','Search roots changed.');await authorize(latest,ids);
   if(start!==revision)throw error('stale','Search source changed.');
   value=pager.page(rows,{query:'ordinary-chats:'+JSON.stringify([p.query,p.includeArchived]),revision:String(start),cursor:p.cursor,pageSize:p.pageSize});
   proof.imported={indexStamp,params:pick(p,['query','includeArchived']),items:value.items.filter(row=>row.imported),revision:start,selection:structuredClone(source.readCodeSelection())};
  }
  else if(request.method==='history.read'){owner=taskOwner(state,p.taskId);if(p.cursor){const entry=bodies.get(p.cursor);if(!entry||entry.revision!==revision||!sameOwner(entry.owner,owner))throw error('stale','Unissued history cursor.');
    if(entry.kind==='history-context'){const currentSelection=source.readCodeSelection();if(entry.selection!==currentSelection.selection||!sameOwner(currentSelection.target,owner))throw error('stale','Context selection changed.');contextMessageId=entry.messageId;proof.selection=entry.selection;proof.owner=owner;proof.roots=state.projects.filter(row=>row.id===owner.projectId).map(row=>[row.id,row.root]);}
    else if(entry.kind==='history-cursor')historyCursor=entry.legacyToken;else throw error('stale','Unissued history cursor.');}await authorize(state,[owner.projectId]);}
  else if(request.method==='messageText.read'){
   if(p.bodyRef.startsWith('code-content:')){const seal=pager.open(p.bodyRef.slice(13),{}),entry=content.get(seal.key);if(!entry||entry.hash!==seal.hash||entry.revision!==revision)throw error('stale','Content changed.');owner=entry.owner;if(owner)await authorize(state,[owner.projectId]);else await authorize(state,state.projects.map(row=>row.id));if(entry.admission==='mutation')await assertMutation();
    const binding={query:'content:'+seal.key,revision:entry.hash,owner},offset=p.cursor?pager.open(p.cursor,binding).offset:0;if(!Number.isSafeInteger(offset)||offset<0||offset>entry.text.length)throw error('stale','Bad content cursor.');let end=Math.min(offset+8192,entry.text.length);if(end<entry.text.length&&/[\uD800-\uDBFF]/.test(entry.text[end-1]))end--;value={kind:'contentChunk',bodyRef:p.bodyRef,encoding:entry.encoding,hash:entry.hash,offset,totalCharacters:entry.text.length,text:entry.text.slice(offset,end),nextCursor:end<entry.text.length?pager.seal({...binding,offset:end}):null};
   }else{const entry=bodies.get(p.bodyRef);if(entry?.kind!=='body'||entry.revision!==revision)throw error('stale','Unissued body reference.');owner=taskOwner(state,entry.owner.taskId);if(owner.projectId!==entry.owner.projectId)throw error('stale','Body owner changed.');await authorize(state,[owner.projectId]);let cursor=null,offset=0;if(p.cursor){const next=bodies.get(p.cursor);if(next?.kind!=='history-text'||next.revision!==revision||next.bodyRef!==p.bodyRef)throw error('stale','Unissued body cursor.');cursor=next.legacyToken;offset=next.offset;}const bodyInput={bodyRef:entry.legacyToken,...(cursor?{cursor}:{})};
    const native=nativeHistory?await legacy.nativeMessageTextRead(bodyInput,owner.taskId,scope=>readNativeHistory(owner.taskId,nativeHistory,{projectId:owner.projectId,...scope})):null;
    const part=native??legacy.messageTextRead(bodyInput);if(!Number.isSafeInteger(offset)||offset<0||offset>part.text.length)throw error('stale','Invalid body offset.');const text=utf8Prefix(part.text.slice(offset),32768),end=offset+text.length;let nextCursor=null;if(end<part.text.length)nextCursor=issueHistory('history-text',cursor,owner,{bodyRef:p.bodyRef,offset:end});else if(part.nextCursor)nextCursor=issueHistory('history-text',part.nextCursor,owner,{bodyRef:p.bodyRef,offset:0});value={...part,text,nextCursor};}
  }
  await current();if(start!==revision)throw error('stale','Source changed before read.');
  switch(request.method){
   case 'code.snapshot':{lastRead=revision;const caps=structuredClone(capability.capabilities);if(!await source.ordinaryManagedGitSupported?.()){for(const method of ['code.worktree.create','code.worktree.archive','code.worktree.recover']){caps.methods=caps.methods.filter(m=>m!==method);caps.availability[method]={available:false};}}if(!boundedSourceError(state)||!source.readCodeSelection().target){caps.methods=caps.methods.filter(m=>m!=='code.error.clear');caps.availability['code.error.clear']={available:false};}if(permitted.has('code.task.delete')){try{source.readOrdinaryDeletionState(true);}catch{caps.methods=caps.methods.filter(m=>m!=='code.task.delete');caps.availability['code.task.delete']={available:false};}}if(source.ordinaryMemoriesSupported?.()!==true){caps.methods=caps.methods.filter(method=>method!=='code.memories.set');caps.availability['code.memories.set']={available:false};}if(source.ordinaryWorkflowsSupported?.()!==true){for(const method of ['code.workflow.save','code.workflow.delete','code.workflow.queue']){caps.methods=caps.methods.filter(m=>m!==method);caps.availability[method]={available:false};}}const selection=source.readCodeSelection();
    if(nativeSnapshot&&source.ordinaryMemoriesSupported?.()===true&&source.ordinaryWorkflowsSupported?.()===true){
     const owners=captureSnapshotOwners(state,selection.target);
     if(owners.query.projects.length<=100&&owners.query.tasks.length<=100&&bytes(owners.query)<=192*1024){
      const rows=await nativeHistory(owners.query);
      if(rows!==null){
       proof.snapshot=()=>{const latest=source.readCodeSelection();if(revision!==start||!isDeepStrictEqual(selection,latest)||!isDeepStrictEqual(owners,captureSnapshotOwners(source.readSnapshotOwners(),latest.target)))throw error('stale','Saved sidebar changed.');};
       proof.snapshot();
       value=nativeCodeSnapshot(rows,owners,selection,String(revision),caps);
      }
     }
    }
    if(!value){const full=nativeSnapshot?source.getState():state;value=projectCodeSnapshot(ordinarySidebarState(full),selection,String(revision),{pager,capabilities:caps,preserveSidebarOrder:hasOrdinaryProjectOrder(full)});}
    value.sourceError=boundedSourceError(state);break;}
   case 'code.projects.page':value=projectCodeProjectsPage(ordinarySidebarState(state),p,pager,{preserveOrder:hasOrdinaryProjectOrder(state)});break;
   case 'code.activity.read':{await authorize(state,[...new Set((state.activityInbox??[]).map(e=>taskOwner(state,e.taskId).projectId))]);const rows=projectCodeRead('code.activity.read',state.activityInbox??[]);value=pager.page(rows,{query:'ordinary-activity',revision:codeRecordRevision(rows),cursor:p.cursor,pageSize:p.pageSize});break;}
   case 'code.tasks.page':value=projectCodeTasksPage(ordinarySidebarState(state),p,pager);break;
   case 'code.task.read':if(['summary','queue'].includes(p.section)){const captured=captureOrdinarySideReview(state,source.readCodeSelection(),source.readCodeDraftRevision?.(p.target));sideReview=captured?{...captured,revision}:null;}if(p.section==='queue'){const selected=source.readCodeSelection(),items=state.task?.promptQueue??[];queueReview=Array.isArray(items)&&items.length<=5&&bytes(items)<=LIMITS.pageBytes?{owner:structuredClone(p.target),selection:selected.selection,revision,items:structuredClone(items)}:null;}const queueModels=p.section==='queue'&&mutationMethods.includes('code.queue.send');value=p.section==='runtime'?{section:'runtime',target:p.target,revision:codeRecordRevision(runtime(state.runtime)),...pager.page([runtime(state.runtime)],{owner:p.target,query:'runtime',revision:codeRecordRevision(runtime(state.runtime)),cursor:p.cursor})}:projectCodeSection(state,p.target,p.section,p.cursor,{pager,ordinarySessionOptions:true,...(p.section==='review'?{previewStatus:source.readNativePreview?.(p.target)}:{})});if(!queueModels)withoutModel(value);
    else if(queueReview)queueReview.headVisible=isFullyReviewedQueueHead(queueReview.items[0],value.items?.[0]?.items?.[0]);
    if(p.section==='review'&&state.task?.check?.action&&value.items?.[0]?.check)value.items[0].check=null;break;
   case 'history.read':{
    const input={taskId:p.taskId,pageSize:p.pageSize,...(historyCursor?{cursor:historyCursor}:{})};
    value=nativeHistory?await legacy.nativeHistoryPage(input,contextMessageId,scope=>readNativeHistory(p.taskId,nativeHistory,{projectId:owner.projectId,...scope})):null;
    value??=contextMessageId?legacy.historyContext({taskId:p.taskId,messageId:contextMessageId}):legacy.historyRead(input);
    for(const row of value.messages)row.bodyRef=issueHistory('body',row.bodyRef,owner,{messageId:row.id});
    if(value.nextCursor)value.nextCursor=issueHistory('history-cursor',value.nextCursor,owner);
    break;
   }
  }
  if(start!==revision)throw error('stale','Source changed during read.');stop();
  return request.method==='messageText.read'?value:projectContent(value,{owner,query:request.method,...(proof.draftContext?{admission:'mutation'}:{}),revision:String(revision)});
 }
 function scheduleLeaseRelease(lease){
  let finish;const done=new Promise(resolve=>{finish=resolve;});releases.add(done);
  queueMicrotask(()=>{try{Promise.resolve(releaseOperation(lease)).then(value=>{if(value!==true){releaseUnknown=true;mutationUnknown=true;}},()=>{releaseUnknown=true;mutationUnknown=true;}).finally(()=>{releases.delete(done);finish();});}catch{releaseUnknown=true;mutationUnknown=true;releases.delete(done);finish();}});
 }
 function request(input,nativeCheckpoint,nativeHistory){
  let captured;try{captured=freeze(structuredClone(input));validateOrdinaryCodeRequest(captured,generation,ORDINARY_CODE_SCOPE);if(seen.has(captured.requestId))throw error('invalid','Duplicate request.');if(captured.method!=='shutdown'&&(seen.size>=LIMITS.requestIds||pending.size+releases.size>=LIMITS.inFlight))throw error('capacity','Request capacity.');if(seen.size<LIMITS.requestIds)seen.add(captured.requestId);}catch(failure){return Promise.reject(failure);}
  if(captured.method==='shutdown')return close().then(value=>respond(captured,value),failure=>respond(captured,safeError(failure),true));
  if(!permitted.has(captured.method))return Promise.resolve(respond(captured,ordinaryCodeUnavailableError(captured.method),true));
  if(captured.method==='code.checkpoint.restore'){
   const receipt=outcome=>respond(captured,{operationId:captured.requestId,method:captured.method,target:captured.params.target,stateRevision:String(revision),outcome:outcome.outcome,...(outcome.value?{value:outcome.value}:{}),...(outcome.error?{error:safeError(outcome.error)}:{})});
   if(mutationUnknown)return Promise.resolve(receipt({outcome:'unknown'}));
   if(!nativeCheckpoint)return Promise.resolve(receipt({outcome:'rejected',error:error('unavailable','Choose a project folder for this restore.')}));
   return checkpointRestore(captured.requestId,{...captured.params,projectCapability:nativeCheckpoint.capability},nativeCheckpoint.publish,receipt);
  }
  const operation=(async()=>{
   const isMutation=['code.message.send','code.image.import',...importPreviewMutations,'code.preview.inspect','code.review.accept','code.preview.start','code.preview.stop','code.error.clear','code.task.delete','code.activity.mark','code.draft.transfer','code.context.handoff','code.context.recent.prepare','code.context.recent.stage','code.context.recent.remove','code.context.recent.preference','code.workflow.save','code.workflow.delete','code.workflow.queue','code.chat.fork','code.session.recover','code.chat.side','code.queue.side','code.lesson.propose','code.lesson.decide','code.refresh','code.check.run','code.validation.run','code.check.cancel','code.work.stop','code.actions.run','code.worktree.setup','code.validation.save','code.reviewer.integrate','code.review.mark','code.queue.add',...queueMutations,'code.plan.update','code.plan.approve','code.sidebar.move','code.project.open','code.project.create','code.worktree.create','code.worktree.archive','code.worktree.recover','code.worktree.open','code.worktree.restore','code.import.remove','code.project.select','code.task.create','code.task.select','code.task.rename','code.task.flags','code.instructions.set','code.memories.set','code.draft.save','code.actions.save','code.runtime.options','code.runtime.models','code.runtime.connect','code.runtime.disconnect','code.goal.set','code.goal.pause',...promptMutations].includes(captured.method);let lease,dispatched=false;
   const target=captured.params.target??captured.params.owner??(promptMutations.has(captured.method)?{projectId:captured.params.projectId,taskId:captured.params.taskId}:null),receipt={operationId:captured.requestId,method:captured.method,target,stateRevision:String(revision)};
   try{
    if(isMutation&&mutationUnknown)return respond(captured,{...receipt,outcome:'unknown',error:safeError(error('unknown','A prior ordinary mutation is unconfirmed.'))});
    const importMutation=importPreviewMutations.includes(captured.method);
    const importRoot=importMutation?source.getState().projects.find(row=>row.id===target.projectId)?.root:null;
    let leaseOwner=null,needsLease=isMutation||captured.method==='code.prompts.read';
    if(captured.method==='messageText.read'&&captured.params.bodyRef.startsWith('code-content:')){const seal=pager.open(captured.params.bodyRef.slice(13),{}),entry=content.get(seal.key);if(!entry||entry.hash!==seal.hash||entry.revision!==revision)throw error('stale','Content changed.');if(entry.admission==='mutation'){needsLease=true;leaseOwner=entry.owner;}}
    if(needsLease){await current();await assertMutation();lease=await acquireOperation(captured,leaseOwner);if(!lease||typeof lease!=='object'||assertOperation(lease)!==true)throw error('unavailable','Operation lease unavailable.');}
    if(captured.method==='code.image.import'){
     return await imageUpload.importStaged(captured.params,lease,image=>{
      const response=freeze(respond(captured,{...receipt,stateRevision:String(revision),outcome:'applied',value:image}));
      dispatched=true;
      if(commitResponse(lease,response)!==true)throw error('unknown','Image response unconfirmed.');
      return response;
     });
    }
    if(importMutation){
     const assertBound=()=>{
      stop();
      const selected=source.readCodeSelection();
      if(mutationUnknown||!importRoot||assertOperation(lease)!==true||!sameOwner(selected.target,target)||selected.selection!==captured.params.expected.selection||source.getState().projects.find(row=>row.id===target.projectId)?.root!==importRoot)throw error('stale','Conversation import owner changed.');
     };
     const check=async()=>{await current();await assertMutation();await authorize(source.getState(),[target.projectId]);await assertMutation();assertBound();};
     return await conversationOwner.mutate(captured.method,captured.params,{assertBound,check,started(){dispatched=true;},publish(value){
      const preview=captured.method==='code.import.prepare'?value:value.preview;
      if(preview&&(preview.conversations.length>100||bytes(preview.conversations)>LIMITS.pageBytes/2)){
       preview.conversations=contentRef(preview.conversations,{owner:target,query:captured.method,admission:'mutation',previewToken:preview.token,revision:String(revision)});
      }
      const response=freeze(respond(captured,{...receipt,stateRevision:String(revision),outcome:'applied',value}));
      if(commitResponse(lease,response)!==true)throw error('unavailable','Import response lease denied.');
      return response;
     }});
    }
    if(isMutation){
     let review=promptMutations.has(captured.method)?promptReview(captured):undefined;
     if(['code.preview.start','code.preview.stop','code.preview.inspect','code.review.accept'].includes(captured.method)){const stamp=previewReview,selected=source.readCodeSelection(),task=source.getState().task;if(!stamp||stamp.revision!==revision||!sameOwner(stamp.owner,captured.params.target)||selected.selection!==stamp.selection||captured.params.expected.selection!==stamp.selection||!sameOwner(selected.target,stamp.owner)||task?.revision!==stamp.taskRevision)throw error('stale','Review the copied tutorial first.');if(['code.preview.inspect','code.review.accept'].includes(captured.method)&&(stamp.previewStatus?.status!=='running'||!stamp.viewerLeaseId||captured.params.revision!==stamp.taskRevision||captured.method==='code.preview.inspect'&&captured.params.viewerLeaseId!==stamp.viewerLeaseId))throw error('stale','Review the owned running preview first.');review={...stamp,assertCurrent:()=>previewReview===stamp&&source.readCodeSelection().selection===stamp.selection&&sameOwner(source.readCodeSelection().target,stamp.owner)&&source.getState().task?.revision===stamp.taskRevision&&(!['code.preview.inspect','code.review.accept'].includes(captured.method)||source.readNativePreview(stamp.owner).viewer?.leaseId===stamp.viewerLeaseId)};}
     if(captured.method==='code.error.clear'){const stamp=sourceErrorReview;review=stamp&&{...stamp,assertCurrent:()=>sourceErrorReview===stamp&&revision===stamp.revision};assertSourceError(captured.params,review,source.getState(),source.readCodeSelection());}
     if(captured.method==='code.task.delete'){const stamp=deletionReview,history=deletionHistory;review=stamp&&{record:stamp.record,historyTotal:history?.total,assertCurrent:()=>deletionReview===stamp&&revision===stamp.revision&&history?.revision===revision&&sameOwner(history?.owner,stamp.record.selection.target),assertRetained:()=>deletionReview===stamp&&deletionHistory===history};assertDeletionReview(captured.params,review,source.readOrdinaryDeletionState());}
     if(captured.method==='code.activity.mark'){const stamp=activityReview;review=stamp&&{...stamp,assertCurrent:()=>activityReview===stamp&&revision===stamp.revision};assertActivityReview(captured.params,review,source.getState(),source.readCodeSelection());}
     if(captured.method==='code.draft.transfer'){
      const p=captured.params,selected=source.readCodeSelection(),target=handoffTarget,original=source.readOrdinaryNewDraft(p.projectId),read=shelfReads.get(JSON.stringify({projectId:p.projectId,taskId:null}));
      const payload=d=>d&&({text:d.text,mode:d.mode??'chat',files:d.files??[],images:d.images??[],annotations:d.annotations??[]});
      if(p.taskId!==null||!target||!original?.draft||!read||!newDraftReview||newDraftReview.selection!==selected.selection||newDraftReview.draftRevision!==original.draftRevision||!sameOwner(newDraftReview.target,selected.target)||read.selection!==selected.selection||!sameOwner(read.target,selected.target)||selected.target?.taskId!==p.targetTaskId||selected.target.projectId!==p.projectId||target.snapshot.task.id!==p.targetTaskId||target.snapshot.task.projectId!==p.projectId||target.snapshot.draft!==null||!target.snapshot.idle||target.snapshot.task.archived||target.snapshot.task.queuePaused!==true||target.snapshot.task.queueHold!==true||read.draftRevision!==original.draftRevision||!isDeepStrictEqual(payload(original.draft),payload(p.expected))||!isDeepStrictEqual(target.snapshot,source.readOrdinaryHandoffSnapshot(p.targetTaskId)))throw error('stale','Review the selected empty recipient and project draft first.');
      const stamp={source:original,target:target.snapshot,selection:selected.selection};
      review={...stamp,assertCurrent:()=>handoffTarget===target&&source.readCodeSelection().selection===stamp.selection&&sameOwner(source.readCodeSelection().target,{projectId:p.projectId,taskId:p.targetTaskId})&&isDeepStrictEqual(source.readOrdinaryNewDraft(p.projectId),stamp.source)&&isDeepStrictEqual(source.readOrdinaryHandoffSnapshot(p.targetTaskId),stamp.target)};
     }
     if(captured.method==='code.context.handoff'){
      const p=captured.params,selected=source.readCodeSelection(),shelf=shelfReads.get(JSON.stringify(p.target)),target=handoffTarget,original=source.readOrdinaryHandoffSnapshot(p.sourceTaskId);
      const suitable=x=>x&&x.idle&&x.task.mode==='muse'&&!x.task.archived&&x.task.queuePaused===true&&x.task.queueHold===true&&x.task.queueEnabled!==false;
      if(!target||!original||!shelf||!handoffSource||handoffSource.selection!==selected.selection||!sameOwner(handoffSource.owner,p.target)||handoffSource.draftRevision!==original.draftRevision||handoffSource.text!==p.text||!suitable(target.snapshot)||!suitable(original)||!sameOwner(selected.target,p.target)||selected.selection!==p.expected.selection||shelf.selection!==selected.selection||!sameOwner(shelf.target,p.target)||shelf.draftRevision!==original.draftRevision||p.sourceTaskId!==p.target.taskId||p.sourceTaskId===p.targetTaskId||p.targetTaskId!==target.snapshot.task.id||p.text!==original.draft?.text||!p.text.trim()||p.files.length||!isDeepStrictEqual(target.snapshot,source.readOrdinaryHandoffSnapshot(p.targetTaskId)))throw error('stale','Review a paused recipient and this exact saved draft first.');
      const stamp={source:{owner:structuredClone(p.target),selection:selected.selection,snapshot:original},target:target.snapshot};
      review={...stamp,assertCurrent:()=>handoffTarget===target&&source.readCodeSelection().selection===stamp.source.selection&&sameOwner(source.readCodeSelection().target,stamp.source.owner)&&isDeepStrictEqual(source.readOrdinaryHandoffSnapshot(p.sourceTaskId),stamp.source.snapshot)&&isDeepStrictEqual(source.readOrdinaryHandoffSnapshot(p.targetTaskId),stamp.target)};
     }
     if(captured.method.startsWith('code.context.recent.')){const stamp=contextReview,p=captured.params,selected=source.readCodeSelection(),current=source.getState();if(!stamp||stamp.revision!==revision||!sameOwner(stamp.owner,p.target)||!sameOwner(selected.target,p.target)||selected.selection!==stamp.selection||p.expected.selection!==stamp.selection||p.projectId!==p.target.projectId||p.taskId!==p.target.taskId||!isDeepStrictEqual(stamp.recent,current.task?.recentContext??null)||captured.method==='code.context.recent.stage'&&stamp.recent?.prepared?.digest!==p.digest)throw error('stale','Review the current recent context first.');review={...stamp,assertCurrent:()=>contextReview===stamp&&source.readCodeSelection().selection===stamp.selection&&sameOwner(source.readCodeSelection().target,stamp.owner)&&isDeepStrictEqual(source.getState().task?.recentContext??null,stamp.recent)};}
     if(captured.method.startsWith('code.lesson.')){const stamp=lessonProject,message=lessonMessage;review=stamp&&{...stamp,...(captured.method==='code.lesson.propose'?{message:message?.record}:{}),assertCurrent:()=>lessonProject===stamp&&revision===stamp.revision&&(captured.method!=='code.lesson.propose'||lessonMessage===message&&message?.revision===revision),assertRetained:()=>lessonProject===stamp&&(captured.method!=='code.lesson.propose'||lessonMessage===message)};assertLessonReview(captured.method,captured.params,review,source.getState(),source.readCodeSelection(),source.readChatHistory);}
     if(captured.method==='code.work.stop'){const stamp=workStopReview;review=stamp&&{...stamp,assertCurrent:()=>workStopReview===stamp,assertRetained:()=>workStopReview===stamp};assertOrdinaryCheck(captured.method,captured.params,review,source.getState(),source.readCodeSelection());}
     if(['code.check.run','code.validation.run','code.check.cancel'].includes(captured.method)){const cancel=captured.method==='code.check.cancel',stamp=cancel?checkReview:validationReview;review=stamp&&{...stamp,assertCurrent:()=>cancel?checkReview===stamp&&isDeepStrictEqual(source.readCodeSelection(),stamp.selection):validationReview===stamp&&revision===stamp.revision,assertRetained:()=>cancel?checkReview===stamp:validationReview===stamp};assertOrdinaryCheck(captured.method,captured.params,review,source.getState(),source.readCodeSelection());}
     if(captured.method==='code.validation.save'){const stamp=validationReview;review=stamp&&{...stamp,assertCurrent:()=>validationReview===stamp&&revision===stamp.revision,assertRetained:()=>validationReview===stamp};assertOrdinaryValidation(captured.params,review,source.getState(),source.readCodeSelection());}
     if(captured.method==='code.sidebar.move'){const stamp=sidebarReview;review=stamp&&{...stamp,assertCurrent:()=>sidebarReview===stamp&&revision===stamp.revision};const orders=assertOrdinarySidebar(captured.params,review,source.getState(),source.readCodeSelection());review={...review,orders};}
     if(captured.method==='code.project.open'){if(typeof resolveProjectDirectory!=='function')throw error('unavailable','Native directory chooser unavailable.');review=await resolveProjectDirectory(captured.params);}
     if(captured.method==='code.import.remove'){
      const p=captured.params,stamp=openedImport,selected=source.readCodeSelection();
      if(!stamp||stamp.id!==p.id||stamp.revision!==revision||stamp.selection.selection!==p.expected.selection||!sameOwner(stamp.selection.target,p.target)||JSON.stringify(selected)!==JSON.stringify(stamp.selection)||!importedReviews.has(stamp.searchRequestId)||JSON.stringify(source.readImportedIdentity(p.id))!==JSON.stringify(stamp.identity))throw error('stale','Read the current imported copy first.');
      review={owner:structuredClone(p.target),selection:p.expected.selection,identity:structuredClone(stamp.identity),assertCurrent:()=>openedImport===stamp&&stamp.revision===revision&&JSON.stringify(source.readCodeSelection())===JSON.stringify(stamp.selection)&&JSON.stringify(source.readImportedIdentity(p.id))===JSON.stringify(stamp.identity)};
     }
     if(captured.method.startsWith('code.workflow.')){
      const stamp=workflowReview;if(!stamp||stamp.revision!==revision)throw error('stale','Review the workflow library first.');
      review={...stamp,assertCurrent:()=>workflowReview===stamp&&source.readCodeSelection().selection===stamp.selection};
      assertOrdinaryWorkflowReview(captured.method,captured.params,review,source.getState(),source.readCodeSelection(),source.ordinaryWorkflowsSupported?.()===true);
     }
     if(captured.method==='code.reviewer.integrate'){const stamp=reviewerIntegration;review=stamp&&{...stamp,assertCurrent:()=>reviewerIntegration===stamp&&revision===stamp.revision,assertRetained:()=>reviewerIntegration===stamp};const state=source.getState();assertReviewerIntegration(captured.params,review,state,source.readCodeSelection(),source.readOrdinaryHandoffSnapshot(stamp?.contract?.parentTaskId));await authorize(state,[stamp.owner.projectId,stamp.contract.parentProjectId]);}
     if(captured.method==='code.review.mark'){
      const stamp=runReview;review=stamp&&{...stamp,assertCurrent:()=>runReview===stamp&&revision===stamp.revision};
      assertOrdinaryRunReview(captured.params,review,source.readCodeSelection(),review?.source);
     }
     if(['code.plan.update','code.plan.approve'].includes(captured.method)){
      const stamp=planReview,p=captured.params,selected=source.readCodeSelection();
      if(!stamp||stamp.revision!==revision||!sameOwner(stamp.owner,p.target)||!sameOwner(selected.target,p.target)||stamp.selection!==selected.selection||p.expected.selection!==stamp.selection)throw error('stale','Review the complete current task summary before changing its plan.');
      review={...stamp,assertCurrent:()=>planReview===stamp&&revision===stamp.revision};
     }
     if(['code.chat.fork','code.session.recover','code.chat.side','code.queue.side'].includes(captured.method)){const stamp=sideReview,p=captured.params;if(!stamp||stamp.revision!==revision||stamp.selection!==p.expected.selection||!sameOwner(stamp.owner,p.target))throw error('stale','Review the current chat first.');review={...stamp,assertCurrent:()=>sideReview===stamp};}
     if(['code.queue.add','code.message.send'].includes(captured.method)){const stamp=queueAddReview;if(!stamp||stamp.revision!==revision)throw error('stale','Review the exact supported saved draft first.');review={...stamp,assertCurrent:()=>queueAddReview===stamp&&source.readCodeSelection().selection===stamp.selection};}
     if(queueMutations.has(captured.method)){
      const p=captured.params,selected=source.readCodeSelection(),stamp=queueReview;
      if(captured.method==='code.queue.send'&&!stamp?.headVisible)throw error('stale','Review the full queued Plan text and saved run options.');
      if(!stamp||stamp.revision!==revision||!sameOwner(stamp.owner,p.target)||selected.selection!==stamp.selection||p.expected.selection!==stamp.selection||!sameOwner(selected.target,stamp.owner))throw error('stale','Review the current saved queue first.');
      review={owner:structuredClone(stamp.owner),selection:stamp.selection,items:structuredClone(stamp.items),assertCurrent:()=>{if(queueReview!==stamp||revision!==stamp.revision)throw error('stale','The reviewed queue changed.');}};
     }
     if(captured.method==='code.worktree.open'){
      const p=captured.params,selected=source.readCodeSelection(),row=worktreeReview?.items.find(item=>item.id===p.id);
      if(!worktreeReview||worktreeReview.revision!==revision||worktreeReview.projectId!==p.projectId||worktreeReview.selection!==selected.selection||p.expected.selection!==selected.selection||!sameOwner(selected.target,p.target)||!row||row.available!==true||row.status!=='ready')throw error('stale','Review the current managed worktree first.');
      const stamp=worktreeReview;review={row:structuredClone(row),assertCurrent:()=>worktreeReview===stamp&&source.readCodeSelection().selection===stamp.selection};
     }
     if(captured.method==='code.instructions.set'){
      const p=captured.params,selected=source.readCodeSelection();
      if(!projectReview||!sameOwner(projectReview.owner,p.target)||p.projectId!==p.target.projectId||selected.selection!==projectReview.selection||!sameOwner(selected.target,projectReview.owner)||projectReview.stamp!==revision)throw error('stale','Review current project instructions first.');
      const capturedReview=projectReview;review={...capturedReview,assertCurrent:()=>revision===capturedReview.stamp};
     }
     if(['code.worktree.create','code.worktree.archive','code.worktree.recover'].includes(captured.method)){
      const p=captured.params,selected=source.readCodeSelection(),row=worktreeReview?.items.find(item=>item.id===p.id);
      if(!worktreeReview||worktreeReview.revision!==revision||worktreeReview.projectId!==p.projectId||worktreeReview.selection!==selected.selection||p.expected.selection!==selected.selection||!sameOwner(selected.target,p.target)||captured.method!=='code.worktree.create'&&(!row||row.available!==true||row.locked===true||captured.method==='code.worktree.recover'&&row.status!=='archived'))throw error('stale','Review this selected managed worktree inventory first.');
      if(!await source.ordinaryManagedGitSupported?.())throw error('unavailable','Pinned managed Git unavailable.');
      const stamp=worktreeReview;review={...structuredClone(stamp),assertCurrent:()=>worktreeReview===stamp&&source.readCodeSelection().selection===stamp.selection};
     }
     if(captured.method==='code.actions.run'){
      const p=captured.params,stamp=actionReview,selected=source.readCodeSelection();
      if(!stamp||stamp.revision!==revision||stamp.source.revision!==p.revision||p.projectId!==p.target.projectId||p.taskId!==p.target.taskId||!sameOwner(stamp.owner,p.target)||!sameOwner(selected.target,p.target)||selected.selection!==stamp.selection||p.expected.selection!==stamp.selection||!stamp.source.actions.some(row=>row.id===p.actionId))throw error('stale','Review this exact saved action and command first.');
      review={selection:structuredClone(selected),source:stamp.checkSource,plan:stamp.checkPlan,actionSource:stamp.source,assertCurrent:()=>actionReview===stamp&&revision===stamp.revision,assertRetained:()=>source.readCodeSelection().selection===stamp.selection};assertOrdinaryCheck(captured.method,p,review,source.getState(),selected);
     }
     if(captured.method==='code.worktree.setup'){
      const p=captured.params,stamp=validationReview,inventory=worktreeReview,selected=source.readCodeSelection(),project=source.getState().activeProject,managed=project?.worktree,row=inventory?.items.find(item=>item.id===managed?.id);
      if(!stamp||stamp.revision!==revision||!inventory||inventory.setupReviewed!==true||inventory.revision!==revision||inventory.projectId!==p.projectId||inventory.selection!==selected.selection||!managed||!row||row.path!==project.root||row.sourceRoot!==managed.sourceRoot||row.branch!==managed.branch||inventory.branch!==managed.branch||row.available!==true||row.status!=='ready'||row.locked===true)throw error('stale','Review the selected original managed worktree and package script first.');
      review={...stamp,managed:structuredClone(managed),inventory:structuredClone(inventory),row:structuredClone(row),assertCurrent:()=>validationReview===stamp&&worktreeReview===inventory&&revision===stamp.revision,assertRetained:()=>validationReview===stamp&&worktreeReview===inventory};assertOrdinaryCheck(captured.method,p,review,source.getState(),selected);
     }
     if(captured.method==='code.actions.save'){
      const p=captured.params,stamp=actionReview,selected=source.readCodeSelection();
      if(!stamp||stamp.revision!==revision||stamp.source.revision!==p.revision||p.projectId!==p.target.projectId||p.taskId!==p.target.taskId||!sameOwner(stamp.owner,p.target)||!sameOwner(selected.target,p.target)||selected.selection!==stamp.selection||p.expected.selection!==stamp.selection)throw error('stale','Review the current project action definitions first.');
      review={...stamp,assertCurrent:()=>actionReview===stamp&&revision===stamp.revision&&source.readCodeSelection().selection===stamp.selection};
     }
     if(captured.method==='code.worktree.restore'){
      const p=captured.params,selected=source.readCodeSelection(),row=worktreeReview?.items.find(item=>item.id===p.id);
      if(!worktreeReview||worktreeReview.revision!==revision||worktreeReview.projectId!==p.projectId||worktreeReview.selection!==selected.selection||p.expected.selection!==selected.selection||!sameOwner(selected.target,p.target)||!row||row.available!==true||row.status!=='archived')throw error('stale','Review the current archived worktree first.');
      const stamp=worktreeReview;review={...structuredClone(stamp),assertCurrent:()=>worktreeReview===stamp&&source.readCodeSelection().selection===stamp.selection};
     }
     if(captured.method==='code.memories.set'){
      const p=captured.params,selected=source.readCodeSelection();
      if(!memoriesReview||!sameOwner(memoriesReview.owner,p.target)||selected.selection!==memoriesReview.selection||!sameOwner(selected.target,memoriesReview.owner)||memoriesReview.stamp!==revision||source.ordinaryMemoriesSupported?.()!==true)throw error('stale','Review current workspace memories first.');
      const capturedReview=memoriesReview;review={...capturedReview,assertCurrent:()=>revision===capturedReview.stamp};
     }
     dispatched=true;const outcome=await dispatchMutation(captured,lease,review,['code.queue.send','code.runtime.models','code.runtime.connect','code.runtime.disconnect'].includes(captured.method)||captured.method==='code.message.send'||captured.method==='code.draft.save'&&captured.params.textOnly===true?nativeHistory:undefined);receipt.stateRevision=String(revision);
     if(outcome.outcome==='unknown')mutationUnknown=true;
     if(outcome.dispatch==='not-started')return respond(captured,{...receipt,outcome:'rejected',error:safeError(outcome.error)});
     await current();await assertMutation();if(promptMutations.has(captured.method))await authorize(source.getState(),[target.projectId]);let postimage=captured.method==='code.draft.transfer'&&outcome.value!==undefined?shelfValue(captured.method,outcome.value,{projectId:captured.params.projectId,taskId:captured.params.targetTaskId}):outcome.value!==undefined&&promptMutations.has(captured.method)?shelfValue(captured.method,outcome.value,target):outcome.value;if(captured.method==='code.draft.save'&&captured.params.textOnly===true&&postimage?.draft){const actual=postimage.draft;postimage={owner:structuredClone(postimage.owner),draft:{text:actual.text,mode:actual.mode,...(actual.updatedAt!==undefined?{updatedAt:actual.updatedAt}:{}),files:[],images:[],annotations:[]}};for(const key of ['files','images','annotations'])if(Array.isArray(actual[key])&&actual[key].length)postimage.draft[key]=contentRef(actual[key],{owner:target,query:'code.draft.save.'+key,admission:'mutation',revision:String(revision)});}const result={...receipt,outcome:outcome.outcome,...(outcome.value!==undefined?{value:projectContent(postimage,{owner:target,query:captured.method,admission:'mutation',revision:String(revision)})}:{}),...(outcome.error?{error:safeError(outcome.error)}:{})};
     const response=freeze(respond(captured,result));if(commitResponse(lease,response)!==true)throw error('unavailable','Operation lease commit denied.');return response;
    }
    const proof={},value=await read(captured,proof,nativeHistory),completedAt=revision;await current();
    if(proof.roots){
     await authorize(chatOwners(),proof.roots.map(([id])=>id));
     const latest=chatOwners(),roots=latest.projects.filter(row=>proof.allRoots||proof.roots.some(([id])=>id===row.id)).map(row=>[row.id,row.root]);
     if(JSON.stringify(roots)!==JSON.stringify(proof.roots)||proof.selection&&(source.readCodeSelection().selection!==proof.selection||!sameOwner(source.readCodeSelection().target,proof.owner)))throw error('stale','Search publication owner changed.');
    }
    if(proof.verifyDiscovery){
     await proof.verifyDiscovery();
     const latest=source.readCodeSelection();
     if(latest.selection!==proof.selection||!sameOwner(latest.target,proof.owner))throw error('stale','Discovery owner changed.');
    }
    if(proof.imageRead){
     await assertMutation();
     const selected=source.readCodeSelection();
     if(mutationUnknown||proof.imageRead!==imageReview||selected.selection!==imageReview.selection
       ||!sameOwner(selected.target,imageReview.owner)||source.readCodeDraftRevision(imageReview.owner)!==imageReview.draftRevision)
      throw error('stale','Image review changed before publication.');
    }
    if(proof.assertPreview){
     await assertMutation();
     if(mutationUnknown)throw error('unavailable','Conversation import unavailable.');
     proof.assertPreview();
    }
    if(captured.method==='code.prompts.read')await assertMutation();
    if(captured.method==='messageText.read'&&captured.params.bodyRef.startsWith('code-content:')){const seal=pager.open(captured.params.bodyRef.slice(13),{}),entry=content.get(seal.key);if(!entry||entry.hash!==seal.hash||entry.revision!==revision)throw error('stale','Content changed.');if(entry.admission==='mutation')await assertMutation();if(entry.previewToken){if(content.get(seal.key)!==entry)throw error('stale','Import preview content changed.');conversationOwner.assertPreviewToken(entry.previewToken);}}
    stop();if(proof.snapshot)proof.snapshot();if(completedAt!==revision)throw error('stale','Source changed before publication.');if(proof.output&&source.readCapturedOutputVersion()!==proof.output.version)throw error('stale','Retained output changed before publication.');const response=respond(captured,value);
    if(captured.method==='code.activity.read'){const rows=value.items,selected=source.readCodeSelection();activityReview=Array.isArray(rows)&&rows.every(row=>isDeepStrictEqual(row,(source.getState().activityInbox??[]).find(e=>e.id===row.id)))?freeze({rows:structuredClone(rows),selection:structuredClone(selected),revision}):null;}
    if(captured.method==='history.read'&&permitted.has('code.task.delete'))deletionHistory=freeze({owner:taskOwner(chatOwners(),captured.params.taskId),total:value.total,revision});
    if(captured.method==='code.task.read'&&captured.params.section==='activity'){
     workStopReview=null;
     const selected=source.readCodeSelection(),check=source.getState().task?.check;
     if(check?.status==='running'&&sameOwner(selected.target,captured.params.target)&&value?.items?.length===1&&value.nextCursor===null){
      const rows=value.items[0]?.items;
      const row=Array.isArray(rows)&&rows.find(item=>item.kind==='check'&&item.id==='check:'+check.id&&item.projectId===selected.target.projectId&&item.taskId===selected.target.taskId&&item.canStop===true&&/^[0-9a-f]{64}$/.test(item.controlId));
      if(row)workStopReview={selection:structuredClone(selected),checkId:check.id,controlId:row.controlId};
     }
    }
    if(captured.method==='code.task.read'&&captured.params.section==='review'){const selected=source.readCodeSelection(),state=source.getState();previewReview=state.activeProject?.demo===true&&['demo','manual','muse'].includes(state.task?.mode)&&sameOwner(selected.target,captured.params.target)?{owner:structuredClone(selected.target),selection:selected.selection,revision,taskRevision:state.task.revision,previewStatus:source.readNativePreview?.(selected.target),viewerLeaseId:source.readNativePreview?.(selected.target)?.viewer?.leaseId}:null;}
    if(captured.method==='code.task.read'&&captured.params.section==='review'){const selected=source.readCodeSelection(),item=value?.items?.length===1&&value.nextCursor===null?value.items[0]:null;taskDiffReview=Array.isArray(item?.changes)&&sameOwner(selected.target,captured.params.target)?{owner:structuredClone(selected.target),selection:selected.selection,revision,rows:structuredClone(item.changes)}:null;}
    if(captured.method==='code.task.read'&&captured.params.section==='summary'&&permitted.has('code.task.delete')){const record=captureDeletionReview(source,value);deletionReview=record?freeze({record,revision}):null;}
    if(captured.method==='code.task.read'&&captured.params.section==='summary'){
     const reviewed=captureOrdinaryPlanReview(source.getState(),source.readCodeSelection(),value);
     planReview=reviewed?freeze({...reviewed,revision}):null;
    }
    if(proof.projectActions)actionReview=isDeepStrictEqual(value,proof.projectActions.source)?freeze(proof.projectActions):null;
    const sidebarState=captured.method==='code.snapshot'?(proof.snapshot?source.readSnapshotOwners(true):source.getState()):null;
    if(['code.snapshot','code.projects.page'].includes(captured.method)){const capturedProject=captureLessonProject(sidebarState??source.getState(),source.readCodeSelection(),captured.method==='code.snapshot'?value.projects?.items:value.items);lessonProject=capturedProject?freeze({...capturedProject,revision}):null;}
    if(captured.method==='messageText.read'&&!captured.params.cursor&&permitted.has('code.lesson.propose')){
     lessonMessage=null;
     // Optional mutation review must not change legacy read-only body paging.
     // Only a complete, selected original message can issue lesson authority.
     if(value.nextCursor===null&&value.captureTruncated!==true&&typeof source.readCodeSelection==='function')try{
      const entry=bodies.get(captured.params.bodyRef),selected=source.readCodeSelection();
      if(entry?.messageId&&sameOwner(entry.owner,selected?.target)){const record=readLessonMessage(source.readChatHistory,entry.owner.taskId,entry.messageId);if(value.text===record.text)lessonMessage=freeze({record,revision});}
     }catch{/* Unreviewable messages remain readable, but cannot authorize lessons. */}
    }
    if(captured.method==='code.task.read'&&captured.params.section==='review'){const selected=source.readCodeSelection(),check=source.getState().task?.check,shown=value?.items?.length===1&&value.nextCursor===null?value.items[0]?.check:null;checkReview=check&&shown?.id===check.id&&shown.status===check.status&&sameOwner(selected.target,captured.params.target)?{selection:structuredClone(selected),checkId:check.id}:null;}
    if(captured.method==='code.task.read'&&captured.params.section==='queue'){
     const selected=source.readCodeSelection(),snapshot=source.readOrdinaryHandoffSnapshot?.(captured.params.target.taskId),shown=value?.items?.length===1&&value.nextCursor===null?value.items[0]:null;
     if(sameOwner(selected.target,captured.params.target)&&snapshot?.task.id===selected.target.taskId&&Array.isArray(shown?.items)&&Array.isArray(snapshot.task.promptQueue)&&shown.items.length===snapshot.task.promptQueue.length&&shown.items.every((row,i)=>row.id===snapshot.task.promptQueue[i].id&&typeof row.text==='string'&&row.text===snapshot.task.promptQueue[i].text)&&shown.queuePaused===snapshot.task.queuePaused&&shown.queueHold===snapshot.task.queueHold)handoffTarget={snapshot,selection:selected.selection};
    }
    if(captured.method==='code.task.read'&&captured.params.section==='session'){const state=source.getState(),selected=source.readCodeSelection(),parent=source.readOrdinaryHandoffSnapshot?.(state.task?.reviewContract?.parentTaskId);const record=captureReviewerIntegration(state,selected,value,parent);reviewerIntegration=record?freeze({...record,revision}):null;}
    if(captured.method==='code.task.read'&&captured.params.section==='session'){
     const selected=source.readCodeSelection(),recent=source.getState().task?.recentContext??null,shown=value?.items?.length===1&&value.nextCursor===null?value.items[0]?.recentContext:undefined;
     contextReview=sameOwner(selected.target,captured.params.target)&&isDeepStrictEqual(shown,recent)?{owner:structuredClone(selected.target),selection:selected.selection,revision,recent:structuredClone(recent)}:null;
    }
    if(captured.method==='code.projects.page'){const validation=captureOrdinaryValidation(source.getState(),source.readCodeSelection(),{projects:value});let plan=null;if(validation&&typeof source.captureOrdinaryProjectChecks==='function')try{plan=await source.captureOrdinaryProjectChecks();}catch{}validationReview=validation?freeze({...validation,revision,plan}):null;}
    if(captured.method==='code.snapshot'){const errorReview=captureSourceError(sidebarState,source.readCodeSelection(),value);sourceErrorReview=errorReview?freeze({...errorReview,revision}):null;const validation=captureOrdinaryValidation(sidebarState,source.readCodeSelection(),value);let plan=null;if(validation&&typeof source.captureOrdinaryProjectChecks==='function')try{plan=await source.captureOrdinaryProjectChecks();}catch{}validationReview=validation?freeze({...validation,revision,plan}):null;const sidebar=captureOrdinarySidebar(sidebarState,source.readCodeSelection());sidebarReview=sidebar?freeze({...sidebar,revision}):null;
     const selected=source.readCodeSelection(),row=value?.projects?.items?.find(item=>item?.id===selected.target?.projectId),currentProject=sidebarState.projects.find(item=>item.id===selected.target?.projectId);
     const state=sidebarState,reviewed=isDeepStrictEqual(value.workflows,state.workflows)?captureOrdinaryWorkflowReview(state,selected,source.ordinaryWorkflowsSupported?.()===true):null;
     workflowReview=reviewed?freeze({...reviewed,revision}):null;
     projectReview=row&&currentProject&&typeof (row.instructions??'')==='string'&&typeof (currentProject.instructions??'')==='string'&&(row.instructions??'')===(currentProject.instructions??'')?{owner:structuredClone(selected.target),selection:selected.selection,text:row.instructions??'',stamp:revision}:null;
     const actual=sidebarState.memories;memoriesReview=selected.target&&source.ordinaryMemoriesSupported?.()===true&&typeof value.memories==='string'&&value.memories===actual?{owner:structuredClone(selected.target),selection:selected.selection,text:actual,stamp:revision}:null;
    }if(proof.imported){const key=JSON.stringify(proof.imported.params);if(importedQuery!==key){importedReviews.clear();importedCursors.clear();importedTextCursors.clear();importedExcerptCursors.clear();importedQuery=key;}if(importedReviews.size>=32){importedReviews.clear();importedCursors.clear();importedTextCursors.clear();importedExcerptCursors.clear();}importedReviews.set(captured.requestId,freeze(proof.imported));}if(lease){freeze(response);if(commitResponse(lease,response)!==true)throw error('unavailable','Operation lease commit denied.');}
    if(proof.checkpointFilePage){
     const page=proof.checkpointFilePage;
     if(checkpointReview!==page.review)throw error('stale','Checkpoint review changed before publication.');
     page.review.progress.set(page.path,{next:page.next,done:page.done});
    }
    if(proof.fileReview)taskFileReview=Array.isArray(value?.files)&&value.files.length===proof.fileReview.rows.length&&value.files.every((row,i)=>row.path===proof.fileReview.rows[i].path&&(row.beforeHash??null)===(proof.fileReview.rows[i].beforeHash??null)&&(row.afterHash??null)===(proof.fileReview.rows[i].afterHash??null))?proof.fileReview:null;if(proof.filePage&&proof.filePage.status==='complete')proof.filePage.review.progress.set(proof.filePage.path,{next:proof.filePage.next,done:proof.filePage.done});
    if(proof.run){const reviewed=captureOrdinaryRunReview(proof.run,source.readCodeSelection(),value);runReview=reviewed?freeze({...reviewed,revision}):null;}
    if(proof.snapshot){const latest=source.readSnapshotOwners();await authorize(latest,latest.projects.map(row=>row.id));await current();proof.snapshot();}
    if(proof.worktree){const selectedId=source.getState().activeProject?.worktree?.id;worktreeReview={...proof.worktree,setupReviewed:Array.isArray(value?.items)&&value.items.some(row=>row?.id===selectedId&&typeof row.branch==='string')};}
    if(proof.imageReview)imageReview=proof.imageReview;
    if(Object.hasOwn(proof,'draftForAction'))queueAddReview=proof.draftForAction;
    if(proof.attachmentReview)attachmentReview=proof.attachmentReview;
    if(proof.sourceNavigation)proof.sourceNavigation();
    if(proof.output?.index)outputReview=freeze(proof.output);
    return response;
   }catch(failure){if(isMutation&&dispatched)mutationUnknown=true;if(isMutation)return respond(captured,{...receipt,stateRevision:String(revision),outcome:dispatched?'unknown':'rejected',error:dispatched?safeError(error('unknown','Unconfirmed operation.')):safeError(failure)});return respond(captured,safeError(failure),true);}
   finally{if(lease)scheduleLeaseRelease(lease);}
  })();
  pending.add(operation);void operation.finally(()=>pending.delete(operation)).catch(()=>{});return operation;
 }
 // Separate private read lane. Only a completed, current original search can
 // confer this imported-row capability. It never uses task/project history grants.
 const transcript = createTranscriptReader({
  source,
  revision: () => revision,
  current: async () => {
   await current();
   if (!permitted.has('code.task.read')) throw error('unavailable','Chat reading is unavailable.');
   const selected = source.readCodeSelection();
   if (!selected.target?.taskId) throw error('unavailable','Select a chat first.');
   await authorize(source.getState(), [selected.target.projectId]);
   await current();
   if (source.readCodeSelection().selection !== selected.selection) throw error('stale','The selected chat changed.');
  },
 });
 function readTranscript(input) {
  if (pending.size + releases.size >= LIMITS.inFlight) return Promise.reject(error('capacity','Transcript capacity.'));
  const operation = transcript.request(structuredClone(input));
  pending.add(operation);
  void operation.finally(() => pending.delete(operation)).catch(() => {});
  return operation;
 }
 function readImported(input,nativeReader){
  if(pending.size+releases.size>=LIMITS.inFlight)return Promise.reject(error('capacity','Imported read capacity.'));
  let p;try{p=structuredClone(input);}catch{return Promise.reject(error('invalid','Invalid imported review request.'));}
  const operation=(async()=>{
   await current();
   if(!p||Object.keys(p).sort().join(',')!=='cursor,id,searchRequestId'||typeof p.id!=='string'||typeof p.searchRequestId!=='string'||p.id.length>200||p.searchRequestId.length>200||p.cursor!==null&&(typeof p.cursor!=='string'||p.cursor.length>100))throw error('invalid','Invalid imported review request.');
   const review=importedReviews.get(p.searchRequestId),row=review?.items.find(row=>row.id===p.id&&row.imported);
   if(!row||review.revision!==revision||JSON.stringify(source.readCodeSelection())!==JSON.stringify(review.selection))throw error('stale','Imported search review is no longer current.');
   const cursor=p.cursor===null?null:importedCursors.get(p.cursor)??importedTextCursors.get(p.cursor)??importedExcerptCursors.get(p.cursor);
   if(p.cursor!==null&&(!cursor||cursor.searchRequestId!==p.searchRequestId||cursor.id!==p.id))throw error('stale','Unissued imported cursor.');
   const check=async()=>{await current();if(importedReviews.get(p.searchRequestId)!==review||review.revision!==revision||JSON.stringify(source.readCodeSelection())!==JSON.stringify(review.selection))throw error('stale','Imported search review changed.');
    if(!review.indexStamp||!isDeepStrictEqual(review.indexStamp,source.readCodeSearchStamp())){
     const rows=projectCodeRead('code.chats.search',await source.searchCodeChats(review.params));
     const latest=rows.find(value=>value.id===p.id&&value.imported);
     if(!latest||JSON.stringify(latest)!==JSON.stringify(row))throw error('stale','Imported search row changed.');
    }
    await current();if(importedReviews.get(p.searchRequestId)!==review||review.revision!==revision||JSON.stringify(source.readCodeSelection())!==JSON.stringify(review.selection))throw error('stale','Imported source changed.');};
   const identity=source.readImportedIdentity(p.id);if(!identity||identity.id!==p.id)throw error('stale','Imported row unavailable.');
   const excerptPage=cursor?.kind==='message-excerpt',textPage=cursor?.kind==='message-text'||excerptPage;
   await check();
   const before=cursor&&!textPage?cursor.before:null,messageId=textPage?cursor.messageId:null,offset=textPage?cursor.offset:0;
   const native=await readNativeHistory(p.id,nativeReader,{fingerprint:identity.fingerprint,before,messageId,offset});
   const page=native??await source.readChatHistory({taskId:p.id,limit:textPage?1:10,...(textPage?{messageId,offset}:before?{before}:{})});
   await check();
   if(page.coverage!=='imported'||!Number.isSafeInteger(page.total)||page.total<0||!Array.isArray(page.messages)||page.messages.length>(textPage?1:10)||textPage&&page.messages.length!==1)throw error('unknown','Imported history unavailable.');
   const messages=page.messages.map(message=>{
    if(typeof message.id!=='string'||typeof message.text!=='string'||!['user','assistant','system'].includes(message.role)||!Number.isSafeInteger(message.textLength)||message.textLength<0||message.textLength>1048576||!Number.isSafeInteger(message.offset)||message.offset<0||message.offset>message.textLength)throw error('unknown','Unsupported imported message.');
    if(textPage&&(message.id!==cursor.messageId||message.offset!==cursor.offset||message.textLength!==cursor.textLength||message.role!==cursor.role||message.at!==cursor.at||message.captureTruncated!==cursor.captureTruncated))throw error('stale','Imported message source changed.');
    // The original API slices 12000 UTF-16 units. Our much smaller code-point
    // prefix cannot reach a split pair at that remote end; offsets remain UTF-16.
    const text=utf8Prefix(message.text,2048),end=message.offset+text.length;
    if(!text.isWellFormed()||end>message.textLength||end<message.textLength&&!text.length)throw error('unknown','Original Unicode text unavailable.');
    if(excerptPage&&hash(text)!==cursor.textSha256)throw error('stale','Viewed imported excerpt changed.');
    if(importedExcerptCursors.size>=2048)throw error('capacity','Imported excerpt capacity; search again.');
    const excerptCursor=randomUUID();importedExcerptCursors.set(excerptCursor,{kind:'message-excerpt',searchRequestId:p.searchRequestId,id:p.id,messageId:message.id,offset:message.offset,textLength:message.textLength,role:message.role,at:message.at,captureTruncated:message.captureTruncated,textSha256:hash(text)});
    let textCursor=null;if(end<message.textLength){if(importedTextCursors.size>=2048)throw error('capacity','Imported text page capacity; search again.');textCursor=randomUUID();importedTextCursors.set(textCursor,{kind:'message-text',searchRequestId:p.searchRequestId,id:p.id,messageId:message.id,offset:end,textLength:message.textLength,role:message.role,at:message.at,captureTruncated:message.captureTruncated});}
    return{role:message.role,at:typeof message.at==='string'?utf8Prefix(message.at,128):null,text,truncated:end<message.textLength,offset:message.offset,textLength:message.textLength,captureTruncated:message.captureTruncated===true,textCursor,excerptCursor};
   });
   let nextCursor=null;if(!textPage&&page.before){if(importedCursors.size>=128)throw error('capacity','Imported history page limit reached; search again.');nextCursor=randomUUID();importedCursors.set(nextCursor,{searchRequestId:p.searchRequestId,id:p.id,before:page.before});}
   const result={searchRequestId:p.searchRequestId,id:p.id,revision:String(review.revision),title:row.title,coverage:'imported',total:page.total,messages,nextCursor,textPage,excerpt:excerptPage?importExcerpt(row.title,{at:page.messages[0].at,text:messages[0].text}):null};
   if(bytes(result)>32768)throw error('capacity','Imported preview byte bound exceeded.');await check();if(JSON.stringify(source.readImportedIdentity(p.id))!==JSON.stringify(identity))throw error('stale','Imported row changed.');openedImport={id:p.id,searchRequestId:p.searchRequestId,revision,selection:structuredClone(review.selection),identity:structuredClone(identity)};return freeze(result);
  })();
  pending.add(operation);void operation.finally(()=>pending.delete(operation)).catch(()=>{});return operation;
 }
 // Explicit local inspection only. Filter before projection; never return prompts,
 // roots, IDs, run options or arbitrary recorded error/reason strings.
 function readProjectDeclarations(input){
  if(pending.size+releases.size>=LIMITS.inFlight)return Promise.reject(error('capacity','Project declaration read capacity.'));
  const p=structuredClone(input),operation=(async()=>{
   await current();if(!p||Object.keys(p).sort().join(',')!=='projectId,revision,selection'||typeof p.projectId!=='string'||!p.projectId||p.projectId.length>200||typeof p.selection!=='string'||p.selection.length>4096||typeof p.revision!=='string'||p.revision!==String(revision)||lastRead!==revision)throw error('stale','Review the current project first.');
   const start=revision,selected=source.readCodeSelection(),state=source.getState(),project=state.projects.find(row=>row.id===p.projectId);
   if(!project||selected.target?.projectId!==p.projectId||selected.selection!==p.selection||state.activeProject?.id!==p.projectId)throw error('stale','Selected project changed.');
   const check=async()=>{await current();const latest=source.getState();if(start!==revision||lastRead!==start||JSON.stringify(source.readCodeSelection())!==JSON.stringify(selected)||latest.activeProject?.id!==p.projectId||latest.projects.find(row=>row.id===p.projectId)?.root!==project.root)throw error('stale','Project owner changed.');await authorize(latest,[p.projectId]);await current();if(start!==revision||JSON.stringify(source.readCodeSelection())!==JSON.stringify(selected))throw error('stale','Project owner changed.');};
   await check();const first=await readProjectDiscoveryDeclarations(project.root);await check();const second=await readProjectDiscoveryDeclarations(project.root);await check();
   if(JSON.stringify(first)!==JSON.stringify(second))throw error('stale','Project declarations changed.');
   return freeze({projectId:p.projectId,selection:p.selection,revision:p.revision,rows:first.rows,withheld:first.withheld,readOnly:true});
  })();pending.add(operation);void operation.finally(()=>pending.delete(operation)).catch(()=>{});return operation;
 }
 function readSchedules(input){
  if(pending.size+releases.size>=LIMITS.inFlight)return Promise.reject(error('capacity','Schedule read capacity.'));
  let p;try{p=structuredClone(input);}catch{return Promise.reject(error('invalid','Invalid schedule inspection.'));}
  const operation=(async()=>{
   await current();
   if(!p||Object.keys(p).sort().join(',')!=='projectId,revision,selection'||typeof p.projectId!=='string'||!p.projectId||p.projectId.length>200||typeof p.selection!=='string'||p.selection.length>200||typeof p.revision!=='string'||p.revision!==String(revision)||lastRead!==revision)throw error('stale','Review the current project first.');
   const start=revision,selected=source.readCodeSelection(),state=source.getState(),project=state.projects.find(row=>row.id===p.projectId);
   if(!project||selected.target?.projectId!==p.projectId||selected.selection!==p.selection||state.activeProject?.id!==p.projectId)throw error('stale','Selected project changed.');
   const check=async()=>{await current();const latest=source.getState();if(start!==revision||lastRead!==start||JSON.stringify(source.readCodeSelection())!==JSON.stringify(selected)||latest.activeProject?.id!==p.projectId||latest.projects.find(row=>row.id===p.projectId)?.root!==project.root)throw error('stale','Schedule owner changed.');await authorize(latest,[p.projectId]);await current();if(start!==revision||JSON.stringify(source.readCodeSelection())!==JSON.stringify(selected))throw error('stale','Schedule owner changed.');};
   await check();const snapshot=source.readCodeSchedules();
   if(!Array.isArray(snapshot.rows)||snapshot.rows.length>50||!Number.isSafeInteger(snapshot.revision)||snapshot.revision<1)throw error('unavailable','Saved schedules are unavailable.');
   const safe=(value,max)=>{if(typeof value!=='string'||Buffer.byteLength(value)>max)throw error('unavailable','Saved schedule text exceeds bounds.');return value.replace(/[\u0000-\u001f\u007f-\u009f]/g,' ');};
   const local=value=>value===null?null:safe(value,256);
   const outcomes=new Set(['completed','failed','stopped','uncertain','timed-out','skipped']);
   const selectedRows=snapshot.rows.filter(row=>row.spec?.projectId===p.projectId);
   const folderIdentity=selectedRows.length?await source.scheduleRootIdentity(project.root):null;
   let withheld=0;const rows=[];
   for(const row of selectedRows){
    if(row.root!==project.root||row.rootIdentity!==folderIdentity){withheld++;continue;}
    if(typeof row.enabled!=='boolean'||!Array.isArray(row.history)||row.history.length>30||row.active&&!['starting','running','waiting'].includes(row.active.status))throw error('unavailable','Saved schedule record is unavailable.');
    const {intervalMinutes,maxRuns}=row.spec;
    if(!Number.isInteger(intervalMinutes)||(intervalMinutes!==0&&(intervalMinutes<15||intervalMinutes>43200))||!Number.isInteger(maxRuns)||maxRuns<1||maxRuns>100||!Number.isInteger(row.attempts)||row.attempts<0||row.attempts>100)throw error('unavailable','Saved schedule limits are unavailable.');
    const recent=row.history.slice(0,3).map(run=>{if(!outcomes.has(run.status))throw error('unavailable','Saved outcome is unavailable.');return {status:run.status,dueAtLocal:local(run.dueAtLocal??null)};});
    rows.push({title:safe(row.spec.title,400),status:row.active?.status??(row.enabled?'enabled':'paused'),intervalMinutes,maxRuns,attempts:row.attempts,nextAtLocal:local(row.nextAtLocal??null),recent,moreHistory:row.history.length>recent.length||row.historyTruncated===true});
   }
   if(selectedRows.length&&await source.scheduleRootIdentity(project.root)!==folderIdentity)throw error('stale','The project folder changed during inspection.');
   await check();if(source.readCodeSchedules().revision!==snapshot.revision)throw error('stale','Saved schedules changed during inspection.');
   const result={projectId:p.projectId,selection:p.selection,revision:p.revision,scheduleRevision:snapshot.revision,timezone:safe(snapshot.timezone,128),rows,withheld,readOnly:true};
   if(bytes(result)>65536)throw error('capacity','Schedule inspection exceeds bounds.');return freeze(result);
  })();
  pending.add(operation);void operation.finally(()=>pending.delete(operation)).catch(()=>{});return operation;
 }
 function removeDraftAttachment(requestId,input){
  const respond=outcome=>freeze({protocol:1,kind:'ordinary-draft-attachment-response',generation,requestId,
   method:draftAttachmentRemovalMethod,result:{outcome}});
  let params;
  try{
   stop();
   if(typeof requestId!=='string'||!requestId||requestId.length>200||seen.has(requestId)
    ||seen.size>=LIMITS.requestIds||pending.size+releases.size>=LIMITS.inFlight)return Promise.resolve(respond('rejected'));
   seen.add(requestId);
   params=freeze(structuredClone(input));
   validateDraftAttachmentRemoval(params);
   if(typeof dispatchDraftAttachmentRemoval!=='function')return Promise.resolve(respond('rejected'));
  }catch{return Promise.resolve(respond('rejected'));}
  const operation=(async()=>{
   if(mutationUnknown)return respond('unknown');
   let lease;
   let dispatched=false;
   try{
    const review=attachmentReview,field=draftAttachmentFields[params.kind];
    const assertReview=()=>{
     const selected=source.readCodeSelection();
     return !!review&&attachmentReview===review&&review.revision===revision
      &&sameOwner(review.owner,params.owner)&&review.selection===params.selection
      &&review.draftRevision===params.draftRevision&&params.index<review.counts[field]
      &&sameOwner(selected.target,params.owner)&&selected.selection===params.selection;
    };
    await current();
    await assertMutation();
    if(!assertReview())return respond('rejected');
    lease=await acquireOperation(freeze({requestId,method:draftAttachmentRemovalMethod,params}));
    if(!lease||assertOperation(lease)!==true||!assertReview())return respond('rejected');
    dispatched=true;
    const outcome=await dispatchDraftAttachmentRemoval({requestId,params},lease,assertReview);
    if(outcome.dispatch==='not-started')return respond('rejected');
    if(outcome.outcome!=='applied')throw error('unknown','Attachment removal is unconfirmed.');
    await current();
    await assertMutation();
    await authorize(source.getState(),[params.owner.projectId]);
    const response=respond('applied');
    if(commitResponse(lease,response)!==true)throw error('unknown','Attachment removal is unconfirmed.');
    return response;
   }catch{
    if(dispatched)mutationUnknown=true;
    return respond(dispatched?'unknown':'rejected');
   }finally{if(lease)scheduleLeaseRelease(lease);}
  })();
  pending.add(operation);
  void operation.finally(()=>pending.delete(operation)).catch(()=>{});
  return operation;
 }
 function draftFilesRequest(method,requestId,input){
  const isAttach=method===draftFileAttachMethod;
  const respond=result=>freeze({protocol:1,kind:'ordinary-draft-files-response',generation,requestId,method,result});
  const rejected=code=>respond({outcome:'rejected',code});
  let params;
  try{
   stop();
   if(typeof requestId!=='string'||!requestId||requestId.length>200||seen.has(requestId)
    ||seen.size>=LIMITS.requestIds||pending.size+releases.size>=LIMITS.inFlight)return Promise.resolve(rejected('unavailable'));
   seen.add(requestId);
   params=freeze(structuredClone(input));
   (isAttach?validateDraftFileAttach:validateDraftFileList)(params);
   if(typeof readDraftFiles!=='function'||typeof dispatchDraftFileAttach!=='function')return Promise.resolve(rejected('unavailable'));
  }catch{return Promise.resolve(rejected('stale'));}
  const listOrder=isAttach?0:++draftFileListSequence;
  const operation=(async()=>{
   if(isAttach&&mutationUnknown)return respond({outcome:'unknown'});
   const stamp=revision,review=draftFileReview;
   let lease,dispatched=false;
   const currentBinding=()=>{
    const selected=source.readCodeSelection();
    return stamp===revision&&sameOwner(selected.target,params.owner)&&selected.selection===params.selection
     &&source.readCodeDraftRevision(params.owner)===params.draftRevision;
   };
   const currentChoice=()=>currentBinding()&&!!review&&draftFileReview===review&&review.stamp===stamp
    &&sameOwner(review.owner,params.owner)&&review.selection===params.selection&&review.draftRevision===params.draftRevision
    &&review.id===params.reviewId
    &&review.rows.some(file=>file.path===params.file.path&&file.hash===params.file.hash);
   const currentList=()=>currentBinding()&&latestDraftFileList===listOrder;
   const valid=isAttach?currentChoice:currentList;
   try{
    await current();await assertMutation();
    if(!isAttach){
     if(listOrder<latestDraftFileList||!currentBinding())return rejected('stale');
     // A later admitted page retires every visible choice from the previous page.
     latestDraftFileList=listOrder;
     draftFileReview=null;
    }
    if(!valid())return rejected('stale');
    lease=await acquireOperation(freeze({requestId,method,params}));
    if(!lease||assertOperation(lease)!==true||!valid())return rejected('stale');
    await authorize(source.getState(),[params.owner.projectId]);
    if(!valid())return rejected('stale');
    let response,listed;
    if(isAttach){
     dispatched=true;
     const outcome=await dispatchDraftFileAttach({requestId,params},lease,currentChoice);
     if(outcome.dispatch==='not-started'){
      const code=outcome.error?.code;
      return rejected(code==='stale-file'?'changed':code==='capacity'?'capacity':code==='conflict'?'duplicate':'stale');
     }
     if(outcome.outcome!=='applied')throw error('unknown','Context file attachment is unconfirmed.');
     response=respond({outcome:'applied'});
    }else{
     const page=await readDraftFiles(params);
     // R76 clients omit query and continue to use the original unfiltered wire shape.
     const id=Object.hasOwn(params,'query')?randomUUID():undefined;
     listed=freeze({owner:params.owner,selection:params.selection,draftRevision:params.draftRevision,stamp,rows:page.rows,id});
     response=respond({outcome:'listed',...page,...(id?{reviewId:id}:{})});
    }
    await current();await assertMutation();
    await authorize(source.getState(),[params.owner.projectId]);
    if(!isAttach&&!currentList())return rejected('stale');
    if(commitResponse(lease,response)!==true)throw error('unknown','Context file response is unconfirmed.');
    if(listed)draftFileReview=listed;
    return response;
   }catch(failure){
    if(dispatched){mutationUnknown=true;return respond({outcome:'unknown'});}
    return rejected(failure?.code==='capacity'?'capacity':failure?.code==='stale'?'stale':'unavailable');
   }finally{if(lease)scheduleLeaseRelease(lease);}
  })();
  pending.add(operation);
  void operation.finally(()=>pending.delete(operation)).catch(()=>{});
  return operation;
 }

 function projectDirectory(requestId,input){
  if(typeof registerProjectDirectory!=='function'||closing||closed||mutationUnknown||typeof requestId!=='string'||!requestId||requestId.length>200||seen.has(requestId)||seen.size>=LIMITS.requestIds||pending.size+releases.size>=LIMITS.inFlight)return Promise.reject(error('unavailable','Directory chooser unavailable.'));
  seen.add(requestId);const operation=(async()=>{await current();await assertMutation();const value=await registerProjectDirectory(structuredClone(input));await current();await assertMutation();return value;})();
  pending.add(operation);void operation.finally(()=>pending.delete(operation)).catch(()=>{});return operation;
 }
 function checkpointRestore(requestId,input,publish,publicReceipt){
  if(closing||closed||mutationUnknown||typeof requestId!=='string'||!requestId||(!publicReceipt&&seen.has(requestId))||typeof publish!=='function'||typeof resolveProjectDirectory!=='function')return Promise.reject(error('unavailable','Checkpoint restore unavailable.'));
  const format=publicReceipt??(value=>value);
  seen.add(requestId);const operation=(async()=>{let lease,dispatched=false;try{
   const {projectCapability,...params}=structuredClone(input),stamp=checkpointReview,selected=source.readCodeSelection(),paths=params.paths;
   if(!stamp||stamp.revision!==revision||stamp.id!==params.id||stamp.sourceRevision!==params.revision||stamp.selection!==params.expected?.selection||!sameOwner(stamp.owner,params.target)||!sameOwner(selected.target,stamp.owner)||selected.selection!==stamp.selection||params.taskId!==stamp.owner.taskId||!Array.isArray(paths)||!paths.length||paths.length>100||new Set(paths).size!==paths.length)throw error('stale','Checkpoint selection changed.');
   const files=paths.map(path=>{
    const file=stamp.files.find(row=>row.path===path);
    if(!stamp.progress.get(path)?.done||!file?.restorable||(!file.beforeHash&&!file.afterHash))throw error('stale','Review every selected checkpoint file first.');
    return {path,beforeHash:file.beforeHash,afterHash:file.afterHash};
   });
   const directory=await resolveProjectDirectory({target:params.target,expected:params.expected,projectCapability});const state=source.getState();if(state.activeProject?.id!==params.target.projectId||state.activeProject.root!==directory.path)throw error('stale','Choose the exact selected project folder.');
   await directory.assertCurrent();const request=freeze({requestId,method:'code.checkpoint.restore',params});lease=await acquireOperation(request);if(!lease||assertOperation(lease)!==true)throw error('unavailable','Operation lease unavailable.');
   const review={owner:stamp.owner,selection:stamp.selection,checkpointId:stamp.id,revision:stamp.sourceRevision,files,assertCurrent:()=>checkpointReview===stamp&&source.readCodeSelection().selection===stamp.selection,publish:async payload=>{await directory.assertCurrent();if(checkpointReview!==stamp)throw error('stale','Checkpoint review changed.');const result=await publish(payload);await directory.verifyIdentity();return result;}};
   dispatched=true;const result=await dispatchMutation(request,lease,review);if(result.outcome!=='applied'){if(result.outcome==='unknown')mutationUnknown=true;return format(result);}
   await directory.verifyIdentity();const response=format(result);
   if(commitResponse(lease,publicReceipt?response:{requestId,method:'code.checkpoint.restore'})!==true)throw error('unknown','Checkpoint receipt unconfirmed.');
   return response;
  }catch(e){if(dispatched){mutationUnknown=true;if(publicReceipt)return format({outcome:'unknown',error:e});throw e;}return format({dispatch:'not-started',outcome:'rejected',error:{code:'stale'}});}finally{if(lease)scheduleLeaseRelease(lease);}})();pending.add(operation);void operation.finally(()=>pending.delete(operation)).catch(()=>{});return operation;
 }
 function conversationImport(requestId,input){
  if(!conversationOwner||closing||closed||mutationUnknown||typeof requestId!=='string'||!requestId||requestId.length>200||seen.has(requestId)||seen.size>=LIMITS.requestIds||pending.size+releases.size>=LIMITS.inFlight)return Promise.reject(error('unavailable','Conversation import unavailable.'));
  seen.add(requestId);const operation=conversationOwner.request(structuredClone(input),requestId).catch(failure=>{if(failure?.code==='unknown')mutationUnknown=true;throw failure;});
  pending.add(operation);void operation.finally(()=>pending.delete(operation)).catch(()=>{});return operation;
 }
 const imageUpload=typeof openDraftImageTransfer==='function'&&typeof dispatchDraftImageAttach==='function'
  ?createOrdinaryDraftImageUpload({generation,source,openTransfer:openDraftImageTransfer,
   assertCurrent:async()=>{await current();await assertMutation();},
   authorize:id=>authorize(source.getState(),[id]),acquireOperation,assertOperation,commitResponse,
   releaseOperation:scheduleLeaseRelease,dispatch:dispatchDraftImageAttach,leaseImportedImage,
   mutationBlocked:()=>mutationUnknown,markUnknown:()=>{mutationUnknown=true;}})
  :null;
 function draftImageUpload(requestId,input){
  if(!imageUpload||closing||closed||typeof requestId!=='string'||!requestId||requestId.length>200
   ||seen.has(requestId)||seen.size>=LIMITS.requestIds||pending.size+releases.size>=LIMITS.inFlight){
   return Promise.resolve({protocol:1,kind:'ordinary-draft-image-upload-response',generation,requestId,method:draftImageAttachMethod,
    result:{outcome:'rejected',code:'unavailable'}});
  }
  seen.add(requestId);
  const operation=imageUpload.request(requestId,structuredClone(input));
  pending.add(operation);
  void operation.finally(()=>pending.delete(operation)).catch(()=>{});
  return operation;
 }
 function readDraftImagePage(input,publicBinding=null){
  if(imageBusy||pending.size+releases.size>=LIMITS.inFlight){
   clearImage();return Promise.reject(error('unavailable','Image read unavailable.'));
  }
  if(input?.offset===0)clearImage();
  imageBusy=true;
  const epoch=imageEpoch;
  if(input?.offset===0){imageTimer=setTimeout(clearImage,30000);imageTimer.unref?.();}
  const operation=(async()=>{
   let decoded;
   try{
    const p=structuredClone(input),review=imageReview;
    const sourceRequested=Object.hasOwn(p??{},'source');
    if(!p||Object.keys(p).sort().join(',')!==(sourceRequested?'draftRevision,imageId,index,offset,projectId,selection,source,taskId':'draftRevision,imageId,index,offset,projectId,selection,taskId')
      ||sourceRequested&&p.source!==true
      ||typeof p.projectId!=='string'||!p.projectId||p.projectId.length>200
      ||p.taskId!==null&&(typeof p.taskId!=='string'||!p.taskId||p.taskId.length>200)
      ||typeof p.selection!=='string'||!p.selection||p.selection.length>4096
      ||!Number.isSafeInteger(p.index)||p.index<0||p.index>=4
      ||!Number.isSafeInteger(p.offset)||p.offset<0||!/^[a-f0-9]{64}$/.test(p.imageId??'')
      ||!review||!sameOwner(review.owner,p)||review.selection!==p.selection
      ||review.draftRevision!==p.draftRevision||review.revision!==revision
      ||typeof readDraftImage!=='function'||typeof readPromptShelf!=='function'||typeof assertMutation!=='function'){
     throw error('unavailable','Image review unavailable.');
    }
    validateRevision(p.draftRevision);
    const image=review.images[p.index],selectedImage=sourceRequested?(image?.annotation?.source??image):image;
    if(!image||image.id!==p.imageId||!selectedImage||!['image/png','image/jpeg','image/webp'].includes(selectedImage.mime)
      ||!Number.isSafeInteger(selectedImage.bytes)||selectedImage.bytes<1||selectedImage.bytes>8*1024*1024){
     throw error('unavailable','Image unavailable.');
    }
    const check=async()=>{
     await current();await assertMutation();
     if(imageEpoch!==epoch||imageReview!==review||revision!==review.revision)throw error('unavailable','Image review changed.');
     const selected=source.readCodeSelection();
     if(selected.selection!==p.selection||!sameOwner(selected.target,review.owner))throw error('unavailable','Selection changed.');
     const state=source.getState();
     if(p.taskId!==null&&!state.tasks.some(t=>t.id===p.taskId&&t.projectId===p.projectId))throw error('unavailable','Owner changed.');
     await authorize(state,[p.projectId]);
     const shelf=await readPromptShelf(review.owner);
     await current();await assertMutation();
     const latest=source.readCodeSelection();
     if(imageEpoch!==epoch||imageReview!==review||revision!==review.revision
       ||latest.selection!==p.selection||!sameOwner(latest.target,review.owner)
       ||shelf.draftRevision!==p.draftRevision||JSON.stringify(shelf.draft)!==review.draft
       ||JSON.stringify(shelf.draft?.images?.[p.index])!==JSON.stringify(image)){
      throw error('unavailable','Draft changed.');
     }
    };
    if(p.offset!==0&&(!imageSession||imageSession.next!==p.offset||imageSession.review!==review
      ||imageSession.index!==p.index||imageSession.id!==p.imageId||imageSession.source!==sourceRequested||Boolean(imageSession.publicHash)!==Boolean(publicBinding)))throw error('unavailable','Image offset unavailable.');
    await check();
    const finalChunk=p.offset+65536>=selectedImage.bytes;
    // Reopen only for admission and the final proof. Intermediate chunks use
    // the verified private buffer, after the same shelf and owner checks.
    if(p.offset===0||finalChunk){
     const url=await readDraftImage({projectId:p.projectId,image:selectedImage});
     await check();
     if(typeof url!=='string'||url.length>Math.ceil(8*1024*1024/3)*4+100)throw error('unavailable','Image unavailable.');
     const match=/^data:(image\/(?:png|jpeg|webp));base64,([A-Za-z0-9+/]+={0,2})$/.exec(url);
     if(!match||match[1]!==selectedImage.mime)throw error('unavailable','Image unavailable.');
     decoded=Buffer.from(match[2],'base64');
     const valid=selectedImage.mime==='image/png'?decoded.subarray(0,8).equals(Buffer.from('89504e470d0a1a0a','hex'))
      :selectedImage.mime==='image/jpeg'?decoded[0]===255&&decoded[1]===216&&decoded[2]===255
      :decoded.toString('ascii',0,4)==='RIFF'&&decoded.toString('ascii',8,12)==='WEBP';
     if(!valid||decoded.length!==selectedImage.bytes||decoded.toString('base64')!==match[2]||hash(decoded)!==selectedImage.id){
      throw error('unavailable','Image integrity changed.');
     }
     if(p.offset===0){
      const publicHash=publicBinding?codeRecordRevision({mime:selectedImage.mime,base64:match[2]}):null;
      imageSession={data:decoded,review,index:p.index,id:p.imageId,source:sourceRequested,next:0,publicHash};decoded=null;
     }
     else if(!decoded.equals(imageSession.data))throw error('unavailable','Image changed.');
    }
    const session=imageSession,end=Math.min(p.offset+65536,session.data.length);
    const result={imageId:selectedImage.id,mediaType:selectedImage.mime,bytes:session.data.length,offset:p.offset,
     data:session.data.subarray(p.offset,end).toString('base64'),done:end===session.data.length};
    session.next=end;
    if(result.done)clearImage();
    if(publicBinding)return {kind:'imageChunk',imageId:result.imageId,hash:session.publicHash,mime:result.mediaType,offset:result.offset,
     totalBytes:result.bytes,base64:result.data,nextCursor:result.done?null:pager.seal({...publicBinding,epoch,offset:end})};
    return result;
   }catch(e){clearImage();throw e;}finally{decoded?.fill(0);}
  })();
  pending.add(operation);
  void operation.finally(()=>{imageBusy=false;pending.delete(operation);}).catch(()=>{});
  return operation;
 }
 function close(){return closePromise??=(async()=>{closing=true;draftContextReview=null;transcript.clear();clearImage();imageReview=null;attachmentReview=null;draftFileReview=null;onClosing();await Promise.allSettled([...pending,...(publication?[publication]:[])]);while(releases.size)await Promise.allSettled([...releases]);try{await imageUpload?.close();await conversationOwner?.close();}catch{releaseUnknown=true;}off();listeners.clear();importedReviews.clear();importedCursors.clear();importedTextCursors.clear();importedExcerptCursors.clear();content.clear();bodies.clear();promptReviews.clear();promptRows.clear();shelfReads.clear();retainedBytes=0;await legacy.close();const result=await closeSource();closed=true;if(releaseUnknown)throw error('unknown','Operation lease cleanup is unconfirmed.');return result;})();}
 function checkAckDeadline(){if(!closing&&!closed&&inFlight&&now()-sentAt>=2000)return schedulePublication(true);}
 return Object.freeze({endpoint:Object.freeze({request,readImported,readTranscript,readSchedules,readProjectDeclarations,readDraftImage:readDraftImagePage,removeDraftAttachment,draftImageUpload,conversationImport,projectDirectory,checkpointRestore,
 browseDraftFiles:(id,params)=>draftFilesRequest(draftFileListMethod,id,params),
 attachDraftFile:(id,params)=>draftFilesRequest(draftFileAttachMethod,id,params),subscribe(fn){stop();if(typeof fn!=='function')throw error('invalid','Invalid listener.');listeners.add(fn);return()=>listeners.delete(fn);},close}),checkAckDeadline,invalidateDraft(){if(!closing&&!closed)invalidate(source.getState());}});
}
