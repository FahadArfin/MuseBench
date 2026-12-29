import {createHmac,randomBytes,timingSafeEqual,createHash} from 'node:crypto';
import {CODE_PAGE_BYTES,CODE_PAGE_RECORDS,codeError} from '../shared/native-code-protocol.mjs';
import {childActions} from '../shared/child-actions.mjs';
const pick=(value,keys)=>Object.fromEntries(keys.filter(k=>value?.[k]!==undefined).map(k=>[k,structuredClone(value[k])]));
export const codeRecordRevision=value=>createHash('sha256').update(JSON.stringify(value)).digest('hex');
export const projectSummary=value=>({...pick(value,['id','name','demo','branch','repositoryUrl','instructions','validationScripts']),scripts:Object.entries(value.scripts??{}).map(([name,command])=>({name,command})),lessons:(value.lessons??[]).map(row=>pick(row,['id','title','text','applicability','status','sourceTaskId','sourceMessageId','createdAt','updatedAt']))});
export const taskSummary=value=>pick(value,['id','projectId','title','mode','createdAt','updatedAt','acceptedRevision','pinned','archived','archivedAt','runtimeBusy','runtimeStatus','runtimeComplete']);
const activity=value=>pick(value,['id','taskId','source','sourceId','kind','at','readAt','title','projectName']);
const work=value=>pick(value,['id','taskId','projectId','title','projectName','label','kind','canStop','controlId']);
const image=value=>({...pick(value,['id','name','mime','bytes']),...(value.annotation?{annotation:{source:pick(value.annotation.source,['id','name','mime','bytes']),marks:structuredClone(value.annotation.marks)}}:{})});
const draft=value=>value?{...pick(value,['text','mode','updatedAt']),files:(value.files??[]).map(row=>pick(row,['path','hash'])),images:(value.images??[]).map(image),annotations:structuredClone(value.annotations??[])}:null;
const queue=value=>({...draft(value),...pick(value,['id','revision','delivery','requiredChecks','at']),runOptions:pick(value.runOptions,['model','budget','reasoning','approval']),...(value.workflow?{workflow:pick(value.workflow,['id','title','phase','index','total'])}:{}),...(value.handoff?{handoff:pick(value.handoff,['id','sourceTaskId','sourceTitle'])}:{})});
const file=value=>pick(value,['path','status','additions','deletions','before','after','binary','approximate','omitted','beforeHash','afterHash','revision','checkpointId','restorable','stale','reviewed']);
const check=value=>value?pick(value,['id','script','status','revision','exitCode','log','startedAt','endedAt']):null;
const compaction=value=>pick(value,['commandId','sessionId','turnId','status','reason','at','itemId','tokensBefore','tokensAfter','summarizedThrough']);
const fork=value=>({...pick(value,['sessionId','sourceSessionId','commandId','lastTurnId','childSessionId','leaveCommandId','status','at','reason']),...(value.release?{release:pick(value.release,['outcome','viewCursor'])}:{})});
const input=value=>({...pick(value,['commandId','sessionId','userInputId','turnId','operation','status','at','reason']),...(value.prompt?{prompt:pick(value.prompt,['revision'])}:{})});
const recent=value=>value?{...pick(value,['count','autoPrepare','stagedDigest']),prepared:value.prepared?{...pick(value.prepared,['version','projectId','taskId','sessionId','count','section','sourceDigest','digest']),compaction:pick(value.prepared.compaction,['itemId','revision']),sources:(value.prepared.sources??[]).map(row=>pick(row,['id','hash']))}:null}:null;
const runtime=value=>{
 const result=pick(value,['status','reason','sdkVersion','hostVersion','sessionId','nativeSessionId','permissionVerified','cleanup','transport','fullAccess','effectiveFullAccess','effectiveShellEnabled','shellEnabled','shellUnavailableReason','turnId','rootTurnId','inputAccepted','runId','planning','operationBusy','foregroundActive','childrenBusy','childWorkPending','sessionSeeded','durableSessions','imagesSupported','modelsSupported','hooksSupported','questionsSupported','steeringSupported','childControlsSupported','compactionSupported','interactiveAvailable','workspaceTools','workspaceToolset','modelId']);
 result.simulation=true;result.liveVerified=false;
 result.runOptions=pick(value?.runOptions,['model','budget','reasoning','approval']);
 if(value?.modelCatalog)result.modelCatalog=projectCodeRead('code.runtime.models',value.modelCatalog).catalog;
 result.children={items:(value?.children?.items??[]).map(row=>({actions:childActions(row),...pick(row,['itemId','turnId','kind','revision','status','controlStatus','objective','label','fallbackText','truncated','controlsUnavailable','childSessionId']),children:(row.children??[]).map(child=>pick(child,['childId','attempt','status','terminal','label','failureReason'])),result:pick(row.result,['summary','text','errorKind'])})),truncated:value?.children?.truncated===true};
 // Approval decision tokens are exposed only with their current request identity.
 if(value?.pending){const p=value.pending;result.pending={...pick(p,['kind','sessionId','approvalId','userInputId','turnId','revision','title','description']),availableChoices:(p.availableChoices??[]).map(row=>pick(row,['label','description','choiceId','scope','decision','decisionToken'])),questions:(p.questions??[]).map(q=>({...pick(q,['id','header','question']),options:(q.options??[]).map(o=>pick(o,['label','description'])),selection:pick(q.selection,['mode','minSelections','maxSelections'])}))};}
 return result;
};
export function createCodePager({generation,projectRecord=value=>value}){
 const secret=randomBytes(32);
 const seal=value=>{const text=Buffer.from(JSON.stringify({generation,...value})).toString('base64url');return text+'.'+createHmac('sha256',secret).update(text).digest('base64url');};
 const open=(token,binding)=>{
  try{const [text,mac,...extra]=token.split('.');if(extra.length||!text||!mac)throw Error();const expected=createHmac('sha256',secret).update(text).digest(),actual=Buffer.from(mac,'base64url');if(actual.length!==expected.length||!timingSafeEqual(actual,expected))throw Error();const value=JSON.parse(Buffer.from(text,'base64url'));for(const [k,v] of Object.entries({generation,...binding}))if(JSON.stringify(value[k])!==JSON.stringify(v))throw Error();return value;}catch{throw codeError('stale','The page cursor no longer matches its generation, owner, query or revision.');}
 };
 return{seal,open,page(rows,{owner=null,query,revision,cursor,pageSize=100}){
  if(!Number.isInteger(pageSize)||pageSize<1||pageSize>100)throw codeError('invalid','Invalid page size.');
  const binding={owner,query,revision},start=cursor?open(cursor,binding).offset:0;
  if(!Number.isSafeInteger(start)||start<0||start>rows.length)throw codeError('stale','Invalid page cursor offset.');
  const items=[];let bytes=1024,index=start;
  for(;index<rows.length&&items.length<Math.min(pageSize,CODE_PAGE_RECORDS);index++){
   const record=projectRecord(rows[index],{owner,query,revision}),size=Buffer.byteLength(JSON.stringify(record));if(size+1024>CODE_PAGE_BYTES)throw codeError('capacity','A record requires the bounded content reader.');if(bytes+size>CODE_PAGE_BYTES)break;items.push(record);bytes+=size;
  }
  return{items,nextCursor:index<rows.length?seal({...binding,offset:index}):null};
 }};
}
export function projectCodeProjectsPage(state,params,pager,{preserveOrder=false}={}){
 const rows=state.projects.map(projectSummary),selected=rows.findIndex(row=>row.id===state.activeProject?.id);if(!preserveOrder&&selected>0)rows.unshift(...rows.splice(selected,1));return pager.page(rows,{owner:null,query:'projects',revision:codeRecordRevision(rows),cursor:params.cursor,pageSize:params.pageSize});
}
export function projectCodeTasksPage(state,params,pager){
 const projectId=params.projectId??null,includeArchived=params.includeArchived===true;
 const rows=state.tasks.filter(row=>(projectId===null||row.projectId===projectId)&&(includeArchived||!row.archived)).map(taskSummary);
 return pager.page(rows,{owner:projectId,query:'tasks:'+JSON.stringify([projectId,includeArchived]),revision:codeRecordRevision(rows),cursor:params.cursor,pageSize:params.pageSize});
}
export function projectCodeSnapshot(state,selection,revision,{pager=createCodePager({generation:'standalone'}),capabilities={fixture:true,realProviders:false,methods:[]},preserveSidebarOrder=false}={}){
 return{revision,selection:selection.selection,active:selection.target,projects:projectCodeProjectsPage(state,{},pager,{preserveOrder:preserveSidebarOrder}),tasks:selection.target?projectCodeTasksPage(state,{projectId:selection.target.projectId,includeArchived:false},pager):{items:[],nextCursor:null},memories:state.memories??'',workflows:(state.workflows??[]).map(row=>({...pick(row,['id','title','scope','checks']),phases:(row.phases??[]).map(phase=>pick(phase,['title','instructions','budget','requiredChecks']))})),capabilities};
}
export function projectCodeSection(state,target,section,cursor,{pager=createCodePager({generation:'standalone'}),previewStatus,ordinarySessionOptions=false}={}){
 if(state.task?.id!==target.taskId||state.activeProject?.id!==target.projectId)throw codeError('stale','Open the requested chat before reading its detail.');
 const t=state.task;let value;
 switch(section){
  case 'summary':value={...taskSummary(t),...pick(t,['request','plan','criteria','planApproved','revision','baselineRevision','previewRevision']),draft:draft(state.drafts?.[target.projectId+':'+target.taskId])};break;
  case 'runtime':value=runtime(state.runtime);break;
  case 'queue':value={...pick(t,['queueEnabled','queuePaused','queueHold','queueError']),items:(t.promptQueue??[]).map(queue)};break;
  case 'activity':value={items:(state.workActivity??[]).filter(row=>row.taskId===target.taskId).map(work),events:(state.activityInbox??[]).filter(row=>row.taskId===target.taskId).map(activity)};break;
  case 'review':value={...pick(t,['revision','planApproved','acceptedRevision','previewRevision']),...(previewStatus?{previewStatus}:{}),changes:(t.changes??[]).map(file),check:check(t.check),checks:(t.checkReceipts??[]).map(check),checkpoints:(state.checkpoints??[]).filter(row=>row.taskId===t.id).map(row=>pick(row,['id','taskId','title','revision','createdAt']))};break;
  case 'session':value={nativeSession:pick(t.nativeSession,['id','seeded','status','transport','fullAccess','workspaceTools','workspaceToolset']),goal:t.goal?{...pick(t.goal,['objective','status']),driver:pick(t.goal.driver,['id','armed','phase','reason','rounds','maxRounds','deadline','minutes','repeatedFailures','lastFailure'])}:null,...(ordinarySessionOptions===true?{runOptions:pick(t.runOptions,['budget','reasoning','approval'])}:{}),recentContext:recent(t.recentContext),forkReceipts:(t.forkReceipts??[]).map(fork),compactionReceipts:(t.compactionReceipts??[]).map(compaction),inputReceipts:(t.inputReceipts??[]).map(input),steeringReceipts:(t.steeringReceipts??[]).map(row=>pick(row,['commandId','turnId','status','text','at'])),reviewContract:t.reviewContract?pick(t.reviewContract,['parentTaskId','parentProjectId','sourceRevision','inputRevision','role','question','budget','createdAt','integratedAt']):null,reviewChildren:t.reviewChildren??[],executionReceipts:(t.executionReceipts??[]).map(row=>pick(row,['id','phase','result','acceptance','delivery','createdAt','updatedAt','runId','nativeSessionId','hostVersion','promptHash','revision','reason']))};break;
  default:throw codeError('invalid','Unknown Code section.');
 }
 const revision=codeRecordRevision(value),page=pager.page([value],{owner:target,query:section,revision,cursor});return{section,target,revision,...page};
}
export function projectCodeRead(method,value){
 switch(method){
  case 'code.runtime.models':return{catalog:{source:value.source,models:(value.models??[]).map(row=>pick(row,['id','label','description','efforts','defaultEffort','isDefault','contextLimit']))}};
  case 'code.child.inspect':return{...pick(value,['sessionId','itemId','revision','childSessionId','status','readAt']),data:{session:pick(value.data?.session,['sessionId','kind','status','modelId','providerId']),history:{...pick(value.data?.history,['mode','available','shortened','reason','totalItems','omittedItems']),items:(value.data?.history?.items??[]).map(row=>pick(row,['itemId','kind','status','tool','text','shortened','recordedAt']))},tokens:pick(value.data?.tokens,['promptTokens','outputTokens','totalTokens']),worktree:pick(value.data?.worktree,['baseCommit','headCommit','ownership','cleanupPolicy','cleanupState','parentDirtyExcluded'])}};
  case 'code.prompts.read':case 'code.draft.transfer':case 'code.prompts.park':case 'code.prompts.restore':case 'code.prompts.remove':return{draft:draft(value.draft),entries:value.entries.map(row=>({id:row.id,draft:draft(row.draft)}))};
  case 'code.worktrees.read':return{...pick(value,['branch','head','dirty']),items:value.items.map(row=>pick(row,['id','branch','base','commit','createdAt','status','available','locked','archiveCommit','archivedAt','recoveredFrom']))};
  case 'code.chats.search':return value.map(row=>({...taskSummary(row),...pick(row,['projectName','snippet','messageId','offset','at']),...(row.imported?{imported:pick(row.imported,['format','sourceName','sourceDigest','importedAt','messageCount','omittedMessages','omittedBlocks','simulation'])}:{})}));
  case 'code.history.find':return{...pick(value,['coverage','wrapped']),hit:value.hit?pick(value.hit,['messageId','role','offset','length','excerptOffset','excerpt','captureTruncated']):null};
  case 'code.context.inspect':return{...pick(value,['characters','estimatedTokens','includedMessages','omittedMessages','truncatedMessages','fileCount','replayedFiles','limit','prompt','historyMode']),attachments:(value.attachments??[]).map(row=>pick(row,['path','hash','text'])),files:(value.files??[]).map(row=>pick(row,['path','hash','characters']))};
  case 'code.review.diff':return file(value);
  case 'code.review.file':return{...pick(value,['taskId','scope','runId','revision','status','reason','capturedAt']),files:value.files.map(row=>({...pick(row,['path','status','beforeHash','afterHash','beforeSize','afterSize','binary','available','reason','countsKnown','additions','deletions']),history:row.history.map(h=>pick(h,['runId','capturedAt','status']))}))};
  case 'code.review.filePage':return{...pick(value,['path','revision','status','reason','nextCursor','totalRows','additions','deletions','approximate']),rows:value.rows.map(row=>pick(row,['kind','oldLine','newLine','text','noNewline','continued','ending']))};
  case 'code.review.checkpoint':return{revision:value.revision,files:value.files.map(file),operations:value.operations.map(row=>pick(row,['id','status','completed','total','pending']))};
  case 'code.review.run':return{...pick(value,['taskId','runId','status','revision','reason','createdAt','capturedAt','omittedFiles','sample']),files:(value.files??[]).map(file)};
  case 'code.review.feedback':return typeof value==='string'?{text:value}:pick(value,['text','revision','taskId','runId','path']);
  case 'code.output.read':return{items:value.items.map(row=>pick(row,['id','label','status','received','length','captureTruncated','sourceTruncated'])),selected:value.selected?pick(value.selected,['id','label','status','received','length','captureTruncated','sourceTruncated','offset','text','match']):null};
  case 'code.actions.read':return{...pick(value,['projectId','taskId','platform','revision','sample']),actions:value.actions.map(row=>({...pick(row,['id','name','cwd','timeoutSeconds','command','shell','supported']),commands:pick(row.commands,['win32','darwin','linux'])}))};
  case 'code.mcp.read':return{...pick(value,['sessionId','readAt','omitted','simulation']),servers:value.servers.map(row=>pick(row,['name','source','transport','oauth']))};
  case 'code.discovery.inspect':return{ownerId:value.ownerId,rows:value.rows.map(row=>({...pick(row,['id','name','revision','transport','headerKeys','environmentKeys','eligible','reason','authEligible','authBindingRevision']),auth:pick(row.auth,['status','reason'])}))};
  case 'code.activity.read':return value.map(activity);
  case 'code.image.import':return image(value);
  case 'code.import.prepare':return{...pick(value,['token','sourceName','sourceDigest','expiresAt','skippedConversations','textBytes','simulation']),conversations:value.conversations.map(importConversation)};
  case 'code.import.search':return value.map(importConversation);
  case 'code.import.confirm':return{...pick(value,['imported','skipped','ids']),preview:projectCodeRead('code.import.prepare',value.preview)};
  case 'code.import.read':return{...pick(value,['total','before','coverage']),messages:value.messages.map(row=>({...pick(row,['id','role','text','at','textLength','offset','captureTruncated']),files:(row.files??[]).map(f=>pick(f,['path','hash'])),images:(row.images??[]).map(image)}))};
  case 'code.source.navigate':return projectSemantic(value);
  default:throw codeError('invalid','No projection exists for this read.');
 }
}
const importConversation=value=>pick(value,['id','title','format','messageCount','textBytes','indexTerms','omittedMessages','omittedBlocks','snippet','duplicate']);
function projectSemantic(value){return{...pick(value,['operation','path','line','column','status','reason','revision','truncated','text','snapshot','engine','elapsedMs']),items:(value.items??[]).map(row=>pick(row,['path','line','column','endLine','endColumn'])),hover:value.hover?pick(value.hover,['path','line','column','endLine','endColumn','display','documentation']):null,scope:{...pick(value.scope,['files','bytes','entries','config','standardLibrary','excludedDirectories']),skipped:pick(value.scope?.skipped,['symlinks','directories'])}};}
