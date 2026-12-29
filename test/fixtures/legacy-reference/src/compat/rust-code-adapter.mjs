import {CODE_METHODS,CODE_PAGE_BYTES,CODE_IMAGE_CHUNK_BYTES,validateCodeRequest,codeMethodDefinition,codeError} from '../shared/native-code-protocol.mjs';
import {createBoundCodeOperation} from '../controller/native-code-boundary.mjs';
import {createRustHostAdapter} from './rust-host-adapter.mjs';
import {createCodePager,codeRecordRevision,projectCodeSnapshot,projectCodeSection,projectCodeRead,projectSummary,taskSummary,projectCodeProjectsPage,projectCodeTasksPage} from './rust-code-projection.mjs';

const guardedCodePublishers=new WeakMap();
export function bindGuardedCodePublisher(adapter,hook){const bind=guardedCodePublishers.get(adapter);if(!bind)throw Error('Code publisher unavailable.');return bind(hook);}

export function createRustCodeAdapter({controller,generation,capabilities=[],resolveProjectCapability,resolveAssetCapability,resolveBinaryCapability,now=Date.now}){
 const content=new Map();let contentBytes=0;
 const grants=new Set(capabilities),pager=createCodePager({generation,projectRecord:projectContent}),legacy=createRustHostAdapter({controller,generation}),listeners=new Set(),seen=new Set(),pending=new Set(),importTokens=new Set();
 let revision=0n,closed=false,closing=null,inFlightInvalidation=null,pendingInvalidation=null,lastRead=null,invalidationSentAt=0,historyHook=null;
 const notify=cause=>{try{historyHook?.(cause);}catch{/* Missing source fence remains conservative. */}};
 const permitted=method=>grants.has(codeMethodDefinition(method).capability)||(grants.has('code.fixture.tutorial-preview')&&controller.fixtureTutorialPreviewAvailable?.()===true&&['code.preview.start','code.preview.stop'].includes(method));
 const available=CODE_METHODS.filter(method=>permitted(method)&&!codeMethodDefinition(method).unavailableReason);
 const availability=Object.fromEntries(CODE_METHODS.map(method=>{const definition=codeMethodDefinition(method),available=permitted(method)&&!definition.unavailableReason;return[method,{available,...(!available?{reason:definition.unavailableReason??'The fixture capability is not granted.'}:{})}];}));
 const capabilityState={fixture:true,realProviders:false,methods:available,availability};
 const publish=event=>{invalidationSentAt=now();inFlightInvalidation=event;notify({kind:'code-event',codeRevision:event.revision,resync:event.resync});for(const listener of listeners)try{listener(event);}catch{listeners.delete(listener);}};
 const off=controller.subscribe(state=>{
  if(closed)return;if(revision===18446744073709551615n){closed=true;return;}revision++;
  const changed=(state.tasks??[]).map(row=>row.id),event={revision:revision.toString(),changedTaskIds:changed.slice(0,100),resync:changed.length>100};
  if(inFlightInvalidation)pendingInvalidation={...event,resync:true};else publish(event);
 });
 const base=request=>({protocol:2,generation,kind:'response',requestId:request.requestId,method:request.method});
 const errorView=error=>({code:['invalid','stale','conflict','unavailable','denied','unknown','capacity'].includes(error?.code)?error.code:'invalid',message:error?.code?error.message:'The fixture operation could not be completed.'});
 const owner=(value,state=controller.getState())=>{
  if(!value||!state.projects.some(row=>row.id===value.projectId)||value.taskId!==null&&!state.tasks.some(row=>row.id===value.taskId&&row.projectId===value.projectId))throw codeError('stale','The project or chat owner is unavailable.');return value;
 };
 const targetTask=(taskId,state=controller.getState())=>{const row=state.tasks.find(row=>row.id===taskId);if(!row)throw codeError('stale','The chat owner is unavailable.');return{projectId:row.projectId,taskId};};
 function contentRef(value,binding){
  const encoding=typeof value==='string'?'utf8':'json',text=encoding==='utf8'?value:JSON.stringify(value),bytes=Buffer.byteLength(text),hash=codeRecordRevision({encoding,text}),key=codeRecordRevision({binding,hash});
  if(!content.has(key)){if(content.size>=2048||contentBytes+bytes>32*1024*1024)throw codeError('capacity','The retained content capacity is exhausted.');content.set(key,{text,binding,hash,encoding});contentBytes+=bytes;}
  return{kind:'contentRef',bodyRef:'code-content:'+pager.seal({key,hash,...binding}),encoding,bytes,characters:text.length,hash,...(Array.isArray(value)?{records:value.length}:{})};
 }
 function projectContent(value,binding={owner:null,query:'response',revision:revision.toString()}){
  if(typeof value==='string')return Buffer.byteLength(value)>16*1024?contentRef(value,binding):value;
  if(Array.isArray(value)){if(value.length>100)return contentRef(value,binding);return value.map(row=>projectContent(row,binding));}
  if(value&&typeof value==='object'){if(value.kind==='contentRef')return value;const result=Object.fromEntries(Object.entries(value).map(([key,row])=>[key,key==='methods'&&Array.isArray(row)&&row.every(method=>CODE_METHODS.includes(method))?row:projectContent(row,binding)]));return Buffer.byteLength(JSON.stringify(result))>CODE_PAGE_BYTES-2048?contentRef(value,binding):result;}
  return value;
 }
 const bounded=value=>{const projected=projectContent(value);if(Buffer.byteLength(JSON.stringify(projected))>CODE_PAGE_BYTES)throw codeError('capacity','The response exceeds its bounded content budget.');return projected;};
 function readContent(p){
  const sealed=pager.open(p.bodyRef.slice('code-content:'.length),{}),entry=content.get(sealed.key);if(!entry||entry.hash!==sealed.hash)throw codeError('stale','The content reference is unavailable in this generation.');
  const binding={query:'content:'+sealed.key,revision:entry.hash,owner:entry.binding.owner??null},offset=p.cursor?pager.open(p.cursor,binding).offset:0;
  if(!Number.isSafeInteger(offset)||offset<0||offset>entry.text.length)throw codeError('stale','The content cursor is invalid.');
  let end=Math.min(offset+8192,entry.text.length);if(end<entry.text.length&&/[\uD800-\uDBFF]/.test(entry.text[end-1]))end--;
  return{kind:'contentChunk',bodyRef:p.bodyRef,encoding:entry.encoding,hash:entry.hash,offset,totalCharacters:entry.text.length,text:entry.text.slice(offset,end),nextCursor:end<entry.text.length?pager.seal({...binding,offset:end}):null};
 }
 const page=(rows,params,query,owner=null)=>pager.page(rows,{owner,query,revision:codeRecordRevision(rows),cursor:params.cursor,pageSize:params.pageSize});
 async function read(request){
  const p=request.params,state=controller.getState();let value;
  switch(request.method){
   case 'hello':return{protocol:2,generation,methods:available,capabilities:capabilityState};
   case 'code.snapshot':lastRead=revision;return projectCodeSnapshot(state,controller.readCodeSelection(),revision.toString(),{pager,capabilities:capabilityState});
   case 'code.projects.page':return projectCodeProjectsPage(state,p,pager);
   case 'code.tasks.page':return projectCodeTasksPage(state,p,pager);
   case 'code.task.read':{const previewStatus=p.section==='review'&&typeof controller.readNativePreview==='function'?controller.readNativePreview(p.target):undefined;return projectCodeSection(state,p.target,p.section,p.cursor,{pager,previewStatus});}
   case 'code.prompts.read':owner(p,state);value=projectCodeRead(request.method,await controller.readPromptShelf(p));return{...value,draftRevision:controller.readCodeDraftRevision(p)};
   case 'code.history.find':owner(p,state);value=await controller.findChatHistory(p);break;
   case 'code.chats.search':{value=projectCodeRead(request.method,await controller.searchCodeChats({query:p.query,includeArchived:p.includeArchived}));let bytes=0;for(const row of value){bytes+=Buffer.byteLength(JSON.stringify(row));if(bytes>32*1024*1024)throw codeError('capacity','The chat search exceeds its bounded snapshot capacity. Narrow the query.');}return page(value,p,'chats:'+JSON.stringify([p.query,p.includeArchived]));}
   case 'code.context.inspect':owner(p,state);value=await controller.inspectContext(p);break;
   case 'code.worktrees.read':owner({projectId:p.projectId,taskId:null},state);value=await controller.inspectWorktrees(p);break;
   case 'code.review.diff':targetTask(p.taskId,state);value=await controller.inspectSourceDiff(p);break;
   case 'code.review.file':targetTask(p.taskId,state);value=await controller.inspectFileReview(p);break;
   case 'code.review.filePage':targetTask(p.taskId,state);value=await controller.readFileReview(p);break;
   case 'code.review.checkpoint':targetTask(p.taskId,state);value=await controller.inspectCheckpoint(p);break;
   case 'code.review.run':targetTask(p.taskId,state);value=await controller.inspectRunChanges(p);break;
   case 'code.review.feedback':targetTask(p.taskId,state);value=await controller.prepareRunFeedback(p);break;
   case 'code.output.read':targetTask(p.taskId,state);value=await controller.readCapturedOutput(p);break;
   case 'code.source.navigate':owner({projectId:p.projectId,taskId:null},state);value=await controller.semanticNavigate(p);break;
   case 'code.actions.read':owner(p,state);value=await controller.inspectProjectActions(p);break;
   case 'code.mcp.read':targetTask(p.taskId,state);value=await controller.readMcpServers(p);break;
   case 'code.discovery.inspect':targetTask(p.taskId,state);value=await controller.inspectDiscoverySources(p);break;
   case 'code.activity.read':return page(projectCodeRead(request.method,state.activityInbox??[]),p,'activity');
   case 'code.import.read':if(!importTokens.has(p.token))throw codeError('stale','The import token is not owned by this generation.');value=await controller.conversationImport({type:'preview',...p});break;
   case 'code.import.search':if(!importTokens.has(p.token))throw codeError('stale','The import token is not owned by this generation.');value=await controller.conversationImport({type:'search',token:p.token,query:p.query});return page(projectCodeRead(request.method,value),p,'import:'+p.token+':'+p.query);
   case 'code.image.read':{
    owner({projectId:p.projectId,taskId:null},state);const encoded=await controller.readImage({projectId:p.projectId,image:p.image});
    const match=/^data:([^;,]+);base64,([A-Za-z0-9+/=]+)$/.exec(encoded);if(!match)throw codeError('invalid','Invalid image encoding.');const bytes=Buffer.from(match[2],'base64'),hash=codeRecordRevision({mime:match[1],base64:match[2]});
    const binding={owner:p.projectId,query:'image:'+p.image.id,revision:hash},offset=p.cursor?pager.open(p.cursor,binding).offset:0;
    if(!Number.isSafeInteger(offset)||offset<0||offset>bytes.length)throw codeError('stale','The image cursor is invalid.');
    const end=Math.min(offset+CODE_IMAGE_CHUNK_BYTES,bytes.length);return{kind:'imageChunk',imageId:p.image.id,hash,mime:match[1],offset,totalBytes:bytes.length,base64:bytes.subarray(offset,end).toString('base64'),nextCursor:end<bytes.length?pager.seal({...binding,offset:end}):null};
   }
   case 'history.read':return legacy.historyRead(p);
   case 'messageText.read':return p.bodyRef.startsWith('code-content:')?readContent(p):legacy.messageTextRead(p);
   case 'state.ack':{
    const acknowledged=BigInt(p.revision);if(acknowledged!==lastRead&&acknowledged!==BigInt(inFlightInvalidation?.revision??'-1'))throw codeError('stale','Ack does not match a delivered revision.');if(inFlightInvalidation&&BigInt(inFlightInvalidation.revision)<=acknowledged)inFlightInvalidation=null;
    if(pendingInvalidation&&BigInt(pendingInvalidation.revision)<=acknowledged)pendingInvalidation=null;
    if(!inFlightInvalidation&&pendingInvalidation&&BigInt(pendingInvalidation.revision)>acknowledged){const event=pendingInvalidation;pendingInvalidation=null;publish(event);}return{acknowledgedRevision:p.revision};
   }
   case 'shutdown':return{persistenceDrained:true,termination:'owner-must-confirm'};
   default:throw codeError('invalid','Read method is not implemented.');
  }
  return projectCodeRead(request.method,value);
 }
 async function mutate(request){
  const p=request.params,definition=codeMethodDefinition(request.method),target=p.target??p.owner??(p.projectId?{projectId:p.projectId,taskId:p.taskId??null}:null);
  const receipt={operationId:request.requestId,method:request.method,target,stateRevision:revision.toString()};let started=false;
  try{
   if(!permitted(request.method))throw codeError('unavailable','The fixture capability is unavailable.');
   if(definition.unavailableReason)throw codeError('unavailable',definition.unavailableReason);
   if(['code.draft.transfer','code.prompts.park','code.prompts.restore','code.prompts.remove'].includes(request.method)){
    owner(p);started=true;let value;
    switch(request.method){case 'code.draft.transfer':value=await controller.transferCodeDraft(p);break;case 'code.prompts.park':value=await controller.parkCodeDraft(p);break;case 'code.prompts.restore':value=await controller.restoreSavedPrompt(p);break;case 'code.prompts.remove':value=await controller.removeSavedPrompt(p);break;}
    return{...receipt,outcome:'applied',stateRevision:revision.toString(),value:{...projectCodeRead(request.method,value),draftRevision:controller.readCodeDraftRevision(request.method==='code.draft.transfer'?{projectId:p.projectId,taskId:p.targetTaskId}:p)}};
   }
   const resolved={};
   if(grants.has('code.fixture.tutorial-preview')&&!grants.has('code.fixture.process')&&['code.preview.start','code.preview.stop'].includes(request.method))resolved.fixtureTutorialPreview=true;
   if(request.method==='code.import.prepare'){
    if(!resolveAssetCapability)throw codeError('unavailable','No conversation source capability is granted.');
    const asset=await resolveAssetCapability({capability:p.sourceCapability,generation,owner:p.target,kind:'conversation'});if(!asset||typeof asset.sourcePath!=='string')throw codeError('invalid','The owned conversation source is invalid.');resolved.sourcePath=asset.sourcePath;
   }
   if(['code.import.confirm','code.import.discard'].includes(request.method)&&!importTokens.has(p.token))throw codeError('stale','The import token is not owned by this generation.');
   if(request.method==='code.project.open'){
    if(!resolveProjectCapability)throw codeError('unavailable','No project chooser capability is granted.');resolved.projectPath=await resolveProjectCapability({capability:p.projectCapability,generation,owner:p.target});
   }
   if(request.method==='code.runtime.connect'&&p.binaryCapability){if(!resolveBinaryCapability)throw codeError('unavailable','No fixture binary capability is granted.');resolved.binary=await resolveBinaryCapability({capability:p.binaryCapability,generation,owner:p.target});}
   if(request.method==='code.image.import'){
    owner(p.owner);if(!resolveAssetCapability)throw codeError('unavailable','No fixture asset capability is granted.');
    const asset=await resolveAssetCapability({capability:p.assetCapability,generation,owner:p.owner,kind:'image'});if(!asset||typeof asset.dataUrl!=='string')throw codeError('invalid','The owned image capability is invalid.');
    started=true;const value=await controller.importImage({...p.owner,name:p.name,dataUrl:asset.dataUrl});return{...receipt,outcome:'applied',value:projectCodeRead(request.method,value),stateRevision:revision.toString()};
   }
   const operation=createBoundCodeOperation({operationId:request.requestId,method:request.method,params:p},{capabilities:[...grants,...(grants.has('code.fixture.tutorial-preview')&&['code.preview.start','code.preview.stop'].includes(request.method)?['code.fixture.process']:[])],resolved});
   started=true;const outcome=await controller.dispatchBoundCode(operation);
   if(outcome.outcome==='applied'&&request.method==='code.import.prepare'){importTokens.clear();importTokens.add(outcome.value.token);}
   if(outcome.outcome==='applied'&&request.method==='code.import.discard')importTokens.delete(p.token);
   return{...receipt,outcome:outcome.outcome,stateRevision:revision.toString(),...(outcome.value!==undefined?{value:outcome.value}:{}),...(outcome.error?{error:outcome.error}:{})};
  }catch(error){return{...receipt,outcome:started?'unknown':'rejected',stateRevision:revision.toString(),error:started?{code:'unknown',message:'The operation was dispatched without a conclusive receipt.'}:errorView(error)};}
 }
 function request(value){
  let validated;try{validated=validateCodeRequest(value,generation);if(closed||closing)throw codeError('unavailable','The Code adapter is closed.');if(seen.has(value.requestId))throw codeError('invalid','Duplicate request ID.');if(seen.size>=100000||pending.size>=32)throw codeError('capacity','Request capacity exceeded.');seen.add(value.requestId);}
  catch(error){return Promise.resolve({...base(value??{}),error:errorView(error)});}
  if(validated.method==='shutdown'){
   if(!grants.has(codeMethodDefinition('shutdown').capability))return Promise.resolve({...base(validated),error:errorView(codeError('unavailable','The fixture capability is unavailable.'))});
   // The shutdown request is not in pending: it owns the drain and cannot wait
   // for itself. The returned receipt follows the same controller close barrier.
   return close().then(result=>({...base(validated),result}),error=>({...base(validated),error:errorView(error)}));
  }
  const operation=(async()=>{try{const definition=codeMethodDefinition(validated.method);if(definition.kind==='mutation'){const receipt=await mutate(validated);let result;try{result=bounded(receipt);}catch{result={...receipt,value:undefined,outcome:receipt.outcome==='rejected'?'rejected':'unknown',error:{code:'capacity',message:'The operation receipt could not be retained within its content budget; do not replay.'}};}notify({kind:'code-receipt',requestId:validated.requestId,method:validated.method,outcome:result.outcome,codeRevision:result.stateRevision});return{...base(validated),result};}if(!grants.has(definition.capability))throw codeError('unavailable','The fixture capability is unavailable.');const result=await read(validated),outgoing=['messageText.read','code.image.read'].includes(validated.method)?result:bounded(result);if(validated.method==='code.snapshot'&&outgoing&&outgoing.kind!=='contentRef'&&typeof outgoing.revision==='string'&&outgoing.revision===result.revision)notify({kind:'code-snapshot',requestId:validated.requestId,codeRevision:outgoing.revision});return{...base(validated),result:outgoing};}catch(error){return{...base(validated),error:errorView(error)};}})();
  pending.add(operation);void operation.finally(()=>pending.delete(operation));return operation;
 }
 function close(){return closing??=(async()=>{const controllerDrain=controller.close();await Promise.allSettled([...pending]);await controllerDrain;off();listeners.clear();content.clear();contentBytes=0;closed=true;return legacy.close();})();}
 function checkAckDeadline(){if(!closed&&!closing&&inFlightInvalidation&&now()-invalidationSentAt>=2000){const latest=pendingInvalidation??inFlightInvalidation;pendingInvalidation=null;publish({...latest,resync:true});}}
 const api=Object.freeze({request,checkAckDeadline,subscribe(listener){listeners.add(listener);return()=>listeners.delete(listener);},close});
 guardedCodePublishers.set(api,hook=>{if(historyHook||typeof hook!=='function')throw Error('Code publisher already bound or unavailable.');historyHook=hook;return()=>revision.toString();});
 return api;
}
