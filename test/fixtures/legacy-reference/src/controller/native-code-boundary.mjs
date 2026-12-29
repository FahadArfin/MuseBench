import {randomUUID} from 'node:crypto';
import {codeMethodDefinition,codeError} from '../shared/native-code-protocol.mjs';
import {ordinaryCodeMethodDefinition} from '../shared/native-ordinary-code-protocol.mjs';
import {projectCodeRead} from '../compat/rust-code-projection.mjs';
import {projectDetails} from '../shared/create-project.mjs';
import {workflowPrompts} from '../shared/workflows.mjs';
import {isDeepStrictEqual} from 'node:util';
import {draftAttachmentRemovalMethod,draftFileAttachMethod,draftImageAttachMethod,validateDraftAttachmentRemoval,validateDraftFileAttach,validateDraftImageAttach} from '../shared/ordinary-draft-attachment.mjs';

const admitted=new WeakMap();
const sameTarget=(a,b)=>a===null&&b===null||!!a&&!!b&&a.projectId===b.projectId&&a.taskId===b.taskId;
const targetOf=state=>state.activeProject?{projectId:state.activeProject.id,taskId:state.task?.id??null}:null;
export function createCodeSelectionTracker({readTarget}){
 const nonce=randomUUID();let epoch=0n,current=structuredClone(readTarget());
 const observe=()=>{const next=readTarget();if(!sameTarget(current,next)){epoch++;current=structuredClone(next);}};
 return{observe,read(){observe();return{target:structuredClone(current),selection:nonce+':'+epoch};}};
}
// Track full payload changes across legacy saves, shelf writes and bound saves.
// Call observe at each committed write, so A -> B -> A does not reuse a revision.
export function createCodeDraftTracker({readDraft}){
 const versions=new Map();
 const signature=value=>{
  if(value==null)return 'null';
  // A repeated save updates the storage timestamp. Only a change to user
  // content (including unrecognized fields retained from older clients)
  // advances the revision used by the owner and its causal readback.
  const {updatedAt,text,mode,files,images,annotations,...retained}=value;
  return JSON.stringify([text,mode??'chat',files??[],images??[],annotations??[],retained]);
 };
 const observe=owner=>{const key=JSON.stringify(owner),next=signature(readDraft(owner)),row=versions.get(key);if(!row)versions.set(key,{version:0n,signature:next});else if(row.signature!==next){row.version++;row.signature=next;}return versions.get(key).version.toString();};
 return{observe,revision:observe};
}
const freeze=value=>{if(value&&typeof value==='object'){Object.values(value).forEach(freeze);Object.freeze(value);}return value;};
export function createBoundCodeOperation(value,{capabilities=[],resolved={}}={}){
 if(!value||Object.keys(value).some(k=>!['operationId','method','params'].includes(k))||typeof value.operationId!=='string'||!value.operationId||value.operationId.length>200)throw codeError('invalid','Invalid bound operation.');
 const definition=codeMethodDefinition(value.method);if(definition.kind!=='mutation')throw codeError('invalid','A read is not a bound operation.');
 definition.validate(value.params);
 if(definition.unavailableReason)throw codeError('unavailable',definition.unavailableReason);
 if(!capabilities.includes(definition.capability))throw codeError('unavailable','The fixture capability is unavailable.');
 const operation=freeze(structuredClone(value));admitted.set(operation,{definition,resolved:freeze(structuredClone(resolved))});return operation;
}
// Identity is only effective against the exact controller constructed with it.
export function createOrdinaryBoundCodeOperation(value,{owner,authorize,assertLease,reviewedJournal,reviewedPrompt,reviewedProject,reviewedMemories,reviewedWorktree,reviewedQueue,reviewedPlan,reviewedRun,reviewedProjectOpen,reviewedSidebar,reviewedImport,reviewedWorkflow,reviewedSide,reviewedValidation,reviewedLesson,reviewedLifecycle,reviewedContext,reviewedHandoff,reviewedTransfer,reviewedCheckpoint,reviewedReviewer,reviewedCheck,reviewedActions,reviewedPreview}={}){
 if(!owner||typeof owner!=='object'||typeof authorize!=='function'||typeof assertLease!=='function'||!value||Object.keys(value).some(k=>!['operationId','method','params'].includes(k))||typeof value.operationId!=='string'||!value.operationId||value.operationId.length>200)throw codeError('invalid','Invalid ordinary bound operation.');
 if(!['code.queue.send','code.runtime.connect','code.runtime.disconnect','code.runtime.models','code.message.send','code.preview.inspect','code.review.accept','code.preview.start','code.preview.stop','code.error.clear','code.task.delete','code.activity.mark','code.draft.transfer','code.context.handoff','code.context.recent.prepare','code.context.recent.stage','code.context.recent.remove','code.context.recent.preference','code.checkpoint.restore','code.lesson.propose','code.lesson.decide','code.refresh','code.check.run','code.validation.run','code.check.cancel','code.work.stop','code.actions.run','code.worktree.setup','code.validation.save','code.reviewer.integrate','code.sidebar.move','code.project.open','code.workflow.save','code.workflow.delete','code.workflow.queue','code.chat.side','code.queue.side','code.review.mark','code.queue.add','code.queue.enabled','code.queue.move','code.queue.beginEdit','code.queue.edit','code.queue.remove','code.queue.pause','code.plan.update','code.plan.approve','code.project.create','code.worktree.create','code.worktree.archive','code.worktree.recover','code.worktree.open','code.worktree.restore','code.import.remove','code.project.select','code.task.create','code.task.select','code.task.rename','code.task.flags','code.instructions.set','code.memories.set','code.draft.save','code.prompts.park','code.prompts.restore','code.prompts.remove','code.actions.save','code.runtime.options','code.goal.set','code.goal.pause','code.chat.fork','code.session.recover'].includes(value.method))throw codeError('unavailable','Ordinary operation is unavailable.');
 const definition=ordinaryCodeMethodDefinition(value.method);if(definition.kind!=='mutation'||definition.grant!=='code.ordinary.local.v1'&&!(['code.queue.send','code.message.send','code.runtime.models','code.runtime.connect'].includes(value.method)&&definition.grant==='code.ordinary.exec.explicit.v1')&&value.method!=='code.checkpoint.restore'&&value.method!=='code.preview.stop'&&!(['code.queue.pause','code.check.cancel','code.work.stop','code.goal.pause','code.session.recover','code.runtime.disconnect'].includes(value.method)&&definition.grant==='code.ordinary.cleanup.v1'))throw codeError('unavailable','Ordinary operation unavailable.');definition.validate(value.params);
 if(value.method==='code.runtime.connect'&&(value.params.transport!=='exec'||value.params.fullAccess!==false||value.params.workspaceTools===true||Object.hasOwn(value.params,'binaryCapability')))throw codeError('unavailable','Only a selected native restricted exec connection can be checked.');
 if(['code.preview.start','code.preview.stop','code.preview.inspect','code.review.accept'].includes(value.method)&&(!reviewedPreview||typeof reviewedPreview.assertCurrent!=='function'||!sameTarget(reviewedPreview.owner,value.params.target)||reviewedPreview.selection!==value.params.expected.selection||value.method==='code.preview.start'&&value.params.script!=='dev'||value.method==='code.preview.inspect'&&(!value.params.viewerLeaseId||value.params.viewerLeaseId!==reviewedPreview.viewerLeaseId)||['code.preview.inspect','code.review.accept'].includes(value.method)&&value.params.revision!==reviewedPreview.taskRevision))throw codeError('stale','Review the copied tutorial first.');
 if(value.method==='code.project.create'&&value.params.template==='tea-store'&&(value.params.name!=='Willow & Leaf tutorial'||value.params.goals!==''||value.params.context!==''))throw codeError('invalid','Review the fixed tutorial copy.');
 if(value.method==='code.project.create'&&!value.params.template){let details;try{details=projectDetails(value.params);}catch{throw codeError('invalid','Invalid local project details.');}if(details.name!==value.params.name)throw codeError('invalid','Use the exact project name without surrounding spaces.');}
 if(['code.task.rename','code.task.flags'].includes(value.method)){const p=value.params;if(!p.target?.taskId||p.id!==p.target.taskId)throw codeError('invalid','Select the exact chat to edit.');if(value.method==='code.task.rename'&&(!p.title.trim()||p.title!==p.title.trim()))throw codeError('invalid','Use a nonempty chat name without surrounding spaces.');if(value.method==='code.task.flags'&&!((typeof p.pinned==='boolean'&&p.archived===undefined)||(typeof p.archived==='boolean'&&p.pinned===undefined)))throw codeError('invalid','Choose exactly one chat flag.');}
 if(value.method==='code.task.create'&&(!['manual','muse'].includes(value.params.mode)||value.params.runOptions!==undefined||value.params.request!==value.params.request.trim()||value.params.request.length>12000))throw codeError('invalid','Only a bounded disconnected manual or Muse chat request is admitted.');
 if(value.method==='code.draft.transfer'&&(!reviewedTransfer||typeof reviewedTransfer.assertCurrent!=='function'||reviewedTransfer.source.owner.projectId!==value.params.projectId||reviewedTransfer.source.owner.taskId!==null||reviewedTransfer.target.task.id!==value.params.targetTaskId))throw codeError('stale','Review the project draft and destination first.');
 if(value.method==='code.context.handoff'&&(!reviewedHandoff||typeof reviewedHandoff.assertCurrent!=='function'||!sameTarget(reviewedHandoff.source.owner,value.params.target)||reviewedHandoff.source.selection!==value.params.expected.selection||reviewedHandoff.target.task.id!==value.params.targetTaskId))throw codeError('stale','Review both saved chat owners first.');
 if(value.method.startsWith('code.context.recent.')&&(!reviewedContext||typeof reviewedContext.assertCurrent!=='function'||!sameTarget(reviewedContext.owner,value.params.target)||reviewedContext.selection!==value.params.expected.selection))throw codeError('stale','Review the selected saved session first.');
 if(value.method.startsWith('code.lesson.')&&(!reviewedLesson||typeof reviewedLesson.assertCurrent!=='function'||typeof reviewedLesson.assertRetained!=='function'||!reviewedLesson.source))throw codeError('stale','Read original project instructions, lessons and source message first.');
 if(['code.error.clear','code.task.delete','code.activity.mark'].includes(value.method)&&(!reviewedLifecycle||typeof reviewedLifecycle.assertCurrent!=='function'||value.method==='code.task.delete'&&typeof reviewedLifecycle.assertRetained!=='function'))throw codeError('stale','Review the selected original record first.');
 if(value.method==='code.message.send'&&(!reviewedJournal||typeof reviewedJournal.assertCurrent!=='function'||!sameTarget(reviewedJournal.owner,value.params.target)||reviewedJournal.selection!==value.params.expected.selection))throw codeError('stale','Review the selected journal draft.');
 let queueReview;
 if(value.method.startsWith('code.workflow.')&&(!reviewedWorkflow||typeof reviewedWorkflow.assertCurrent!=='function'||!sameTarget(reviewedWorkflow.owner,value.params.target)||reviewedWorkflow.selection!==value.params.expected.selection||!Array.isArray(reviewedWorkflow.workflows)||!Array.isArray(reviewedWorkflow.items)))throw codeError('stale','Review the current workflow library first.');
 if(value.method.startsWith('code.queue.')&&value.method!=='code.queue.side'){const p=value.params;if(!reviewedQueue||typeof reviewedQueue.assertCurrent!=='function'||!sameTarget(reviewedQueue.owner,p.target)||p.expected.selection!==reviewedQueue.selection||!Array.isArray(reviewedQueue.items))throw codeError('stale','Review the selected saved queue first.');queueReview={owner:freeze(structuredClone(reviewedQueue.owner)),selection:reviewedQueue.selection,items:freeze(structuredClone(reviewedQueue.items)),...(value.method==='code.queue.add'?{draftRevision:reviewedQueue.draftRevision,draft:freeze(structuredClone(reviewedQueue.draft)),settings:freeze(structuredClone(reviewedQueue.settings))}:{}),assertCurrent:reviewedQueue.assertCurrent};}
 if(value.method==='code.checkpoint.restore'){
  const review=reviewedCheckpoint,paths=value.params.paths,files=review?.files??(review?[review]:[]);
  if(!review||typeof review.assertCurrent!=='function'||typeof review.publish!=='function'||!paths.length||paths.length!==files.length||new Set(paths).size!==paths.length||review.checkpointId!==value.params.id||review.revision!==value.params.revision||!sameTarget(review.owner,value.params.target)||review.selection!==value.params.expected.selection||!files.every((file,i)=>file.path===paths[i]&&file.beforeHash!==file.afterHash&&[file.beforeHash,file.afterHash].every(hash=>hash===null||/^[a-f0-9]{64}$/.test(hash))))throw codeError('stale','Review each selected checkpoint file first.');
 }
 if(value.method==='code.project.open'&&(!reviewedProjectOpen||typeof reviewedProjectOpen.path!=='string'||typeof reviewedProjectOpen.assertCurrent!=='function'||typeof reviewedProjectOpen.verifyIdentity!=='function'))throw codeError('stale','A retained native directory chooser grant is required.');
 if(value.method==='code.sidebar.move'&&(!reviewedSidebar||typeof reviewedSidebar.assertCurrent!=='function'||!reviewedSidebar.orders))throw codeError('stale','Read the current sidebar before ordering it.');
 let sideReview;if(['code.chat.fork','code.session.recover','code.chat.side','code.queue.side'].includes(value.method)){const p=value.params;if(!reviewedSide||typeof reviewedSide.assertCurrent!=='function'||!sameTarget(reviewedSide.owner,p.target)||p.expected.selection!==reviewedSide.selection||(value.method!=='code.session.recover'&&p.taskId!==p.target.taskId))throw codeError('stale','Review the current chat source first.');const {assertCurrent,...record}=reviewedSide;sideReview={...freeze(structuredClone(record)),assertCurrent};}
 if(value.method==='code.reviewer.integrate'&&(!reviewedReviewer||typeof reviewedReviewer.assertCurrent!=='function'||typeof reviewedReviewer.assertRetained!=='function'))throw codeError('stale','Review the completed reviewer first.');
 if(value.method==='code.validation.save'&&(!reviewedValidation||typeof reviewedValidation.assertCurrent!=='function'||typeof reviewedValidation.assertRetained!=='function'||!reviewedValidation.source))throw codeError('stale','Read the complete validation profile first.');
 if(['code.check.run','code.validation.run','code.check.cancel','code.work.stop','code.actions.run','code.worktree.setup'].includes(value.method)&&(!reviewedCheck||typeof reviewedCheck.assertCurrent!=='function'))throw codeError('stale','Review the current project check first.');
 if(value.method==='code.actions.save'){
  const p=value.params;
  if(!reviewedActions||typeof reviewedActions.assertCurrent!=='function'||!sameTarget(reviewedActions.owner,p.target)||reviewedActions.selection!==p.expected.selection||reviewedActions.source?.revision!==p.revision||p.projectId!==p.target.projectId||p.taskId!==p.target.taskId)throw codeError('stale','Read the current project action definitions first.');
 }
 let runReview;
 if(value.method==='code.review.mark'){
  const p=value.params;
  if(!reviewedRun||typeof reviewedRun.assertCurrent!=='function'||!sameTarget(reviewedRun.owner,p.target)||reviewedRun.selection!==p.expected.selection||reviewedRun.source?.taskId!==p.taskId||reviewedRun.source?.runId!==p.runId)throw codeError('stale','Read the complete original capture first.');
  runReview={owner:freeze(structuredClone(reviewedRun.owner)),selection:reviewedRun.selection,source:freeze(structuredClone(reviewedRun.source)),assertCurrent:reviewedRun.assertCurrent};
 }
 let planReview;
 if(['code.plan.update','code.plan.approve'].includes(value.method)){
  const p=value.params;
  if(!p.target?.taskId||!reviewedPlan||typeof reviewedPlan.assertCurrent!=='function'||!sameTarget(reviewedPlan.owner,p.target)||p.expected.selection!==reviewedPlan.selection||typeof reviewedPlan.summaryRevision!=='string'||!reviewedPlan.original||typeof reviewedPlan.original!=='object')throw codeError('stale','Review the complete selected task summary first.');
  planReview={owner:freeze(structuredClone(reviewedPlan.owner)),selection:reviewedPlan.selection,summaryRevision:reviewedPlan.summaryRevision,original:freeze(structuredClone(reviewedPlan.original)),assertCurrent:reviewedPlan.assertCurrent};
 }
 let projectReview;
 if(value.method==='code.instructions.set'){
  const p=value.params;
  if(!reviewedProject||typeof reviewedProject.assertCurrent!=='function'||!sameTarget(reviewedProject.owner,p.target)||reviewedProject.selection!==p.expected.selection||p.projectId!==p.target.projectId||typeof reviewedProject.text!=='string'||p.text!==p.text.trim())throw codeError('stale','Review the selected project before editing its instructions.');
  projectReview={owner:freeze(structuredClone(reviewedProject.owner)),selection:reviewedProject.selection,text:reviewedProject.text,assertCurrent:reviewedProject.assertCurrent};
 }
 let memoriesReview;
 if(value.method==='code.memories.set'){
  const p=value.params;
  if(!reviewedMemories||typeof reviewedMemories.assertCurrent!=='function'||!sameTarget(reviewedMemories.owner,p.target)||reviewedMemories.selection!==p.expected.selection||typeof reviewedMemories.text!=='string'||p.text!==p.text.trim())throw codeError('stale','Review the selected workspace memories first.');
  memoriesReview={owner:freeze(structuredClone(reviewedMemories.owner)),selection:reviewedMemories.selection,text:reviewedMemories.text,assertCurrent:reviewedMemories.assertCurrent};
 }
 let review;
 if(value.method.startsWith('code.prompts.')){
  const p=value.params,expectedOwner={projectId:p.projectId,taskId:p.taskId};
  if(!reviewedPrompt||!sameTarget(reviewedPrompt.owner,expectedOwner)||typeof reviewedPrompt.selection!=='string'||!reviewedPrompt.selection||typeof reviewedPrompt.draftRevision!=='string'||!/^\d+$/.test(reviewedPrompt.draftRevision))throw codeError('stale','Review the selected prompt shelf first.');
  if(value.method!=='code.prompts.park'&&(reviewedPrompt.id!==p.id||!reviewedPrompt.draft||typeof reviewedPrompt.draft.text!=='string'))throw codeError('stale','The exact saved prompt was not reviewed.');
  review=freeze(structuredClone(reviewedPrompt));
 }
 if(value.method==='code.worktree.open'&&(!reviewedWorktree||typeof reviewedWorktree.assertCurrent!=='function'||typeof reviewedWorktree.authorizeDestination!=='function'||reviewedWorktree.row?.id!==value.params.id))throw codeError('stale','Review the managed worktree first.');
 if(value.method==='code.import.remove'&&(!reviewedImport||typeof reviewedImport.assertCurrent!=='function'||reviewedImport.identity?.id!==value.params.id||!sameTarget(reviewedImport.owner,value.params.target)||reviewedImport.selection!==value.params.expected.selection))throw codeError('stale','Read the imported conversation first.');
 const operation=freeze(structuredClone(value));admitted.set(operation,{definition,owner,authorize,assertLease,reviewedJournal,reviewedPrompt:review,reviewedProject:projectReview,reviewedMemories:memoriesReview,reviewedWorktree,reviewedQueue:queueReview,reviewedPlan:planReview,reviewedRun:runReview,reviewedProjectOpen,reviewedSidebar,reviewedImport,reviewedWorkflow,reviewedSide:sideReview,reviewedValidation,reviewedLesson,reviewedLifecycle,reviewedContext,reviewedHandoff,reviewedTransfer,reviewedCheckpoint,reviewedReviewer,reviewedCheck,reviewedPreview,resolved:value.method==='code.project.open'?{projectPath:reviewedProjectOpen.path}:{}});return operation;
}
export function ordinaryJournalReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedJournal??null;}
export function ordinaryLifecycleReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedLifecycle??null;}
export function ordinaryTransferReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedTransfer??null;}
export function ordinaryHandoffReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedHandoff??null;}
export function ordinaryContextReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedContext??null;}
export function ordinaryCheckpointReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedCheckpoint??null;}
export function ordinaryPreviewReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedPreview??null;}
export function ordinaryLessonReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedLesson??null;}
export function ordinaryReviewerReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedReviewer??null;}
export function ordinaryCheckReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedCheck??null;}
export function ordinaryValidationReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedValidation??null;}
export function ordinarySidebarReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedSidebar??null;}
export function ordinaryProjectOpenReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedProjectOpen??null;}
export function ordinaryImportReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedImport??null;}
export function ordinaryWorkflowReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedWorkflow??null;}
export function ordinarySideReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedSide??null;}
export function ordinaryRunReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedRun??null;}
export function ordinaryPlanReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedPlan??null;}
export function ordinaryQueueReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedQueue??null;}
export function ordinaryWorktreeReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedWorktree??null;}
// This private operation is admitted only by the original ordinary host.
export function createOrdinaryDraftAttachmentOperation(value,{owner,authorize,assertLease,assertReview,readImage,imageAnnotation}){
 if(!owner||typeof authorize!=='function'||typeof assertLease!=='function'||typeof assertReview!=='function'
  ||typeof value.operationId!=='string'||!value.operationId||value.operationId.length>200){
  throw codeError('invalid','Invalid saved draft attachment operation.');
 }
 const validate=value.method===draftAttachmentRemovalMethod?validateDraftAttachmentRemoval
  :value.method===draftFileAttachMethod?validateDraftFileAttach
  :value.method===draftImageAttachMethod?validateDraftImageAttach:null;
 if(!validate||value.method===draftImageAttachMethod&&typeof readImage!=='function')throw codeError('invalid','Invalid saved draft attachment operation.');
 validate(value.params);
 const operation=freeze({operationId:value.operationId,method:value.method,params:structuredClone(value.params)});
 admitted.set(operation,{definition:{validate},owner,authorize,assertLease,assertReview,readImage,imageAnnotation:imageAnnotation?freeze(structuredClone(imageAnnotation)):null,resolved:{}});
 return operation;
}
export function assertOrdinaryDraftAttachmentReview(operation,owner){
 ordinaryBoundFence(operation,owner);
 if(admitted.get(operation)?.assertReview?.()!==true)throw codeError('stale','Review the selected draft attachment again.');
}
export function ordinaryDraftImage(operation,owner){
 assertOrdinaryDraftAttachmentReview(operation,owner);
 return admitted.get(operation)?.readImage?.();
}
export function ordinaryDraftImageAnnotation(operation,owner){assertOrdinaryDraftAttachmentReview(operation,owner);return admitted.get(operation)?.imageAnnotation??null;}
export function ordinaryBoundFence(operation,owner){const meta=admitted.get(operation);if(!meta)throw codeError('invalid','Unadmitted operation.');if(!meta.owner)return null;if(meta.owner!==owner)throw codeError('unavailable','Operation belongs to another source owner.');return meta.authorize;}
// Trusted metadata only, captured from an endpoint-issued immutable review.
// Never read a review payload from public action/request fields.
export function ordinaryProjectReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedProject??null;}
export function ordinaryMemoriesReview(operation,owner){ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedMemories??null;}
export function ordinaryPromptReview(operation,owner){
 ordinaryBoundFence(operation,owner);return admitted.get(operation)?.reviewedPrompt??null;
}
export function assertBoundLease(operation,owner){const fence=ordinaryBoundFence(operation,owner);if(fence&&admitted.get(operation).assertLease()!==true)throw codeError('unavailable','Operation lease is unavailable.');}
export function isFixtureTutorialPreviewOperation(operation){return admitted.get(operation)?.resolved?.fixtureTutorialPreview===true;}
export function validateBoundCodeOperation(operation){
 if(!admitted.has(operation))throw codeError('invalid','Bound operation was not admitted by the closed registry.');
 admitted.get(operation).definition.validate(operation.params);return operation;
}
export function checkBoundCodePreconditions(operation,{selection,state,draftRevision}){
 validateBoundCodeOperation(operation);const p=operation.params,definition=admitted.get(operation).definition;
 if(['selection','navigation'].includes(definition.targetMode)&&(!sameTarget(p.target,selection.target)||p.expected.selection!==selection.selection))throw codeError('stale','The selected project or chat changed.');
 const owner=p.owner??(definition.targetMode==='owner'&&p.projectId?{projectId:p.projectId,taskId:p.taskId}:p.target);
 if(owner&&(!state.projects.some(row=>row.id===owner.projectId)||owner.taskId!==null&&!state.tasks.some(row=>row.id===owner.taskId&&row.projectId===owner.projectId)))throw codeError('stale','The project or chat owner is unavailable.');
 if(operation.method==='code.task.select'&&p.searchProjectId!==undefined){const destination=state.tasks.find(row=>row.id===p.id);if(!destination||destination.projectId!==p.searchProjectId||(destination.archived===true)!==(p.searchArchived===true))throw codeError('stale','The searched chat or its archive state changed.');}
 if([draftAttachmentRemovalMethod,draftFileAttachMethod,draftImageAttachMethod].includes(operation.method)){
  if(!sameTarget(selection.target,p.owner)||selection.selection!==p.selection)throw codeError('stale','The selected draft owner changed.');
  if(draftRevision(p.owner)!==p.draftRevision)throw codeError('conflict','The draft changed.');
 }
 if(operation.method==='code.draft.save'&&draftRevision(p.owner)!==p.expectedDraftRevision)throw codeError('conflict','The draft changed.');
 if(operation.method==='code.draft.save'&&p.textOnly===true&&(!sameTarget(selection.target,p.owner)||selection.selection!==p.selection))throw codeError('stale','The selected draft owner changed.');
 if(p.expectedRevision!==undefined){const item=state.task?.promptQueue?.find(row=>row.id===p.id);if(!item||(item.revision??0)!==p.expectedRevision)throw codeError('stale','The queued prompt changed.');}
 if(p.expectedTurnId!==undefined&&state.runtime?.turnId!==p.expectedTurnId)throw codeError('stale','The active turn changed.');
 if(operation.method==='code.work.stop'&&!state.workActivity?.some(row=>row.taskId===p.taskId&&row.id===p.id&&row.controlId===p.controlId&&row.canStop))throw codeError('stale','The work control changed.');
 if(operation.method.startsWith('code.child.')){const child=state.runtime?.children?.items?.find(row=>row.itemId===p.itemId);if(state.runtime?.sessionId!==p.sessionId||!child||child.revision!==p.revision||p.childId&&Math.max(...(child.children??[]).filter(row=>row.childId===p.childId).map(row=>row.attempt))!==p.attempt)throw codeError('stale','The child session, item or attempt changed.');}
 if(operation.method==='code.runtime.approval'){
  const pending=state.runtime?.pending;
  if(!pending||pending.sessionId!==p.sessionId||pending.approvalId!==p.approvalId||pending.revision!==p.revision)throw codeError('stale','The pending approval changed.');
  if(!pending.availableChoices?.some(row=>row.decisionToken===p.decisionToken&&row.scope==='once'&&['approved','denied','abort'].includes(row.decision)))throw codeError('stale','The approval decision token changed.');
 }
 if(operation.method==='code.runtime.input'){const pending=state.runtime?.pending;if(pending?.kind!=='input'||pending.sessionId!==p.sessionId||pending.userInputId!==p.userInputId||pending.turnId!==p.turnId||pending.revision!==p.revision)throw codeError('stale','The native question changed.');}
 if(operation.method==='code.session.compact'&&(state.runtime?.sessionId!==p.sessionId||state.runtime?.turnId!==p.turnId))throw codeError('stale','The compacted session or turn changed.');
}
export async function checkBoundCodeResourcePreconditions(operation,{inspectProjectActions,inspectRunChanges,inspectCheckpoint,readCurrentRevision}){
 const p=operation.params;let actual;
 switch(operation.method){
  case 'code.actions.save':case 'code.actions.run':actual=(await inspectProjectActions({projectId:p.projectId,taskId:p.taskId})).revision;break;
  case 'code.review.mark':actual=(await inspectRunChanges({taskId:p.taskId,runId:p.runId})).revision;break;
  case 'code.checkpoint.restore':actual=(await inspectCheckpoint({taskId:p.taskId,id:p.id})).revision;break;
  case 'code.review.accept':case 'code.preview.inspect':actual=await readCurrentRevision();break;
  default:return;
 }
 if(actual!==p.revision)throw codeError('stale','The reviewed source or definition revision changed.');
}
export function actionForBoundCode(operation){
 validateBoundCodeOperation(operation);const {target,expected,...fields}=operation.params,{backend}=admitted.get(operation).definition,resolved=admitted.get(operation).resolved;
 if(operation.method==='code.checkpoint.restore')return{type:'restoreCheckpoint',...fields};
 if(operation.method==='code.project.create'&&fields.template==='tea-store')return{type:'createDemo'};
 if(operation.method==='code.project.open'){if(typeof resolved.projectPath!=='string')throw codeError('unavailable','An owned project capability is required.');return{type:'openProject',path:resolved.projectPath};}
 if(operation.method==='code.import.prepare'){if(typeof resolved.sourcePath!=='string')throw codeError('unavailable','An owned conversation source capability is required.');return{type:'prepareConversationImport',source:resolved.sourcePath};}
 if(operation.method==='code.runtime.connect'){const {binaryCapability,...rest}=fields;if(admitted.get(operation).owner)return{type:'connectMuse',...rest};if(binaryCapability&&!resolved.binary)throw codeError('unavailable','An owned fixture runtime capability is required.');return{type:'connectMuse',...rest,...(resolved.binary?{binary:resolved.binary}:{})};}
 if(operation.method==='code.runtime.approval')return{type:'runtimeDecision',decision:fields.decisionToken};
 if(operation.method==='code.task.select'){const {searchProjectId,searchArchived,...selection}=fields;return {type:backend,...selection};}
 if(operation.method==='code.draft.save'){const {owner,expectedDraftRevision,...draft}=operation.params;return{type:'saveDraft',...owner,...draft};}
 if(backend.startsWith('child.'))return{type:'childControl',...fields,action:backend.slice(6)};
 return{type:backend,...fields};
}
export const rejectedCodeOutcome=error=>({dispatch:'not-started',outcome:'rejected',error:{code:['invalid','stale','conflict','unavailable','denied','capacity'].includes(error?.code)?error.code:'invalid',message:error?.message??'Operation rejected.'}});
export const unknownCodeOutcome=error=>({dispatch:'started',outcome:'unknown',error:{code:'unknown',message:error?.message??'No authoritative operation receipt was observed.'}});

// Each case proves the named effect. A fulfilled dispatch or unchanged state is
// not a success receipt. The parent calls this only after durable persistence.
export function evidenceForBoundCode(operation,before,after){
 const p=operation.params,task=after.task,project=after.projects.find(row=>row.id===(p.projectId??p.target?.projectId));
 const equal=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
 if(operation.method.startsWith('code.child.')&&operation.method!=='code.child.inspect'){
  const action=admitted.get(operation).definition.backend.slice(6),receipt=task?.childControlReceipts?.find(row=>row.status==='accepted'&&row.sessionId===p.sessionId&&row.itemId===p.itemId&&row.revision===p.revision&&row.action===action&&row.childId===p.childId&&row.attempt===p.attempt&&!before.task?.childControlReceipts?.some(old=>old.commandId===row.commandId));
  if(receipt)return{taskId:task.id,commandId:receipt.commandId,sessionId:receipt.sessionId,itemId:receipt.itemId,revision:receipt.revision,action:receipt.action,status:'accepted',...(p.childId?{childId:p.childId,attempt:p.attempt}:{})};
  return null;
 }
 switch(operation.method){
  case 'code.child.inspect':{
   const row=after.runtime?.childInspections?.find(row=>row.sessionId===p.sessionId&&row.itemId===p.itemId&&row.revision===p.revision&&row.status==='ready');
   const child=after.runtime?.children?.items?.find(row=>row.itemId===p.itemId&&row.revision===p.revision);
   if(task?.id===p.taskId&&after.activeProject?.id===p.target.projectId&&after.runtime?.permissionVerified&&after.runtime.sessionId===p.sessionId&&child&&row?.childSessionId===child.childSessionId&&row.data?.session?.sessionId===child.childSessionId)return projectCodeRead('code.child.inspect',row);
   break;
  }
  case 'code.project.select':if(after.activeProject?.id===p.id)return{projectId:p.id};break;
  case 'code.task.select':if(task?.id===p.id)return{projectId:task.projectId,taskId:p.id};break;
  case 'code.project.open':if(after.activeProject?.root===admitted.get(operation).resolved.projectPath)return{projectId:after.activeProject.id};break;
  case 'code.project.create':if(after.activeProject?.id&&!before.projects.some(row=>row.id===after.activeProject.id)&&(p.template==='tea-store'?after.activeProject.demo===true&&after.task?.mode==='demo':after.activeProject.name===p.name))return{projectId:after.activeProject.id};break;
  case 'code.worktree.open':if(after.activeProject?.worktree?.id===p.id)return{projectId:after.activeProject.id,worktreeId:p.id,branch:after.activeProject.worktree.branch};break;
  case 'code.task.create':if(task?.id&&!before.tasks.some(row=>row.id===task.id)&&task.request===p.request&&task.mode===p.mode)return{projectId:task.projectId,taskId:task.id};break;
  case 'code.task.rename':{const row=after.tasks.find(row=>row.id===(p.id??p.target.taskId));if(row?.title===p.title)return{taskId:row.id,title:row.title};break;}
  case 'code.task.flags':{const row=after.tasks.find(row=>row.id===p.id);if(row&&(p.pinned===undefined||row.pinned===p.pinned||p.archived===true&&!row.pinned)&&(p.archived===undefined||row.archived===p.archived))return{taskId:row.id,pinned:row.pinned,archived:row.archived};break;}
  case 'code.task.delete':if(!after.tasks.some(row=>row.id===p.id))return{taskId:p.id,deleted:true};break;
  case 'code.instructions.set':if(project?.instructions===p.text.trim())return{projectId:project.id,text:project.instructions};break;
  case 'code.memories.set':if(after.memories===p.text.trim())return{text:after.memories};break;
  case 'code.lesson.propose':{const prior=before.projects.find(row=>row.id===p.projectId)?.lessons??[],lesson=project?.lessons?.find(row=>!prior.some(old=>old.id===row.id)&&row.sourceTaskId===p.taskId&&row.sourceMessageId===p.messageId&&row.text===p.text.trim()&&row.status==='proposed');if(lesson)return{projectId:project.id,lessonId:lesson.id,status:lesson.status};break;}
  case 'code.lesson.decide':{const lesson=project?.lessons?.find(row=>row.id===p.id),status={accept:'accepted',reject:'rejected',revoke:'revoked'}[p.decision];if(lesson?.status===status)return{projectId:project.id,lessonId:lesson.id,status};break;}
  case 'code.plan.update':if(task?.plan===p.plan&&equal(task.criteria,p.criteria)&&task.planApproved===false)return{taskId:task.id,plan:task.plan,criteria:task.criteria,approved:false};break;
  case 'code.plan.approve':if(task?.planApproved===true)return{taskId:task.id,revision:task.revision,approved:true};break;
  case 'code.validation.save':if(equal(project?.validationScripts,p.scripts))return{projectId:project.id,scripts:project.validationScripts};break;
  case 'code.validation.run':if(task?.validationRun?.status==='running'&&task.check?.id!==before.task?.check?.id&&task.check?.revision===task.validationRun.revision)return{taskId:task.id,checkId:task.check.id,revision:task.validationRun.revision,status:task.validationRun.status};break;
  case 'code.check.run':case 'code.worktree.setup':if(task?.check?.id!==before.task?.check?.id&&task?.check?.script===p.script)return{taskId:task.id,checkId:task.check.id,revision:task.check.revision,status:task.check.status};break;
  case 'code.actions.run':if(task?.check?.id!==before.task?.check?.id&&task?.check?.action?.id===p.actionId&&task.check.action.definitionRevision===p.revision)return{taskId:task.id,checkId:task.check.id,actionId:p.actionId,definitionRevision:p.revision,status:task.check.status};break;
  case 'code.check.cancel':if(before.task?.check?.id&&task?.check?.id===before.task.check.id&&task.check.status==='cancelled')return{taskId:task.id,checkId:task.check.id,status:'cancelled'};break;
  case 'code.preview.start':if(after.preview?.script===p.script&&['starting','running'].includes(after.preview.status))return{taskId:task?.id??null,script:p.script,status:after.preview.status};break;
  case 'code.preview.stop':if(after.preview?.status==='stopped')return{taskId:task?.id??null,stopped:true};break;
  case 'code.preview.inspect':if(task?.previewRevision===p.revision&&after.preview?.status==='running')return{taskId:task.id,revision:p.revision,inspected:true};break;
  case 'code.review.accept':{const checkpoint=after.checkpoints.find(row=>row.taskId===task?.id&&row.revision===p.revision);if(task?.acceptedRevision===p.revision&&checkpoint)return{taskId:task.id,revision:p.revision,checkpointId:checkpoint.id};break;}
  case 'code.checkpoint.restore':{const checkpoint=after.checkpoints.find(row=>row.id===p.id&&row.taskId===p.taskId);if(checkpoint?.revision===task?.revision)return{taskId:p.taskId,checkpointId:p.id,revision:task.revision,paths:p.paths};break;}
  case 'code.goal.set':if(task?.goal?.objective===p.objective.trim()&&task.goal.status===p.status)return{taskId:task.id,objective:task.goal.objective,status:task.goal.status};break;
  case 'code.goal.pause':if(!task?.goal?.driver?.armed)return{taskId:task.id,armed:false};break;
  case 'code.goal.continue':{const driver=task?.goal?.driver;if(driver?.id!==before.task?.goal?.driver?.id&&driver?.armed&&driver.maxRounds===p.maxRounds&&driver.minutes===p.minutes)return{taskId:task.id,driverId:driver.id,armed:true,maxRounds:driver.maxRounds,deadline:driver.deadline};break;}
  case 'code.reviewer.create':{const contract=task?.reviewContract,receipt=task?.executionReceipts?.find(row=>row.acceptance==='accepted');if(contract?.parentTaskId===p.parentTaskId&&contract.role===p.role&&contract.question===p.question&&receipt&&!before.tasks.some(row=>row.id===task.id))return{taskId:task.id,parentTaskId:p.parentTaskId,sourceRevision:contract.sourceRevision,receiptId:receipt.id,acceptance:'accepted'};break;}
  case 'code.reviewer.integrate':{const contract=before.task?.reviewContract,draft=after.drafts?.[contract?.parentProjectId+':'+contract?.parentTaskId];if(before.task?.id===p.taskId&&task?.id===contract?.parentTaskId&&draft?.text?.startsWith('Independent '+contract.role+' findings from chat '+p.taskId+', revision '+contract.sourceRevision+'.'))return{taskId:task.id,reviewerTaskId:p.taskId,sourceRevision:contract.sourceRevision,draft:{text:draft.text,mode:draft.mode,files:draft.files,images:draft.images??[]}};break;}
  case 'code.reviewer.cancel':{const ids=before.task?.reviewChildren??[];if(ids.length&&ids.every(id=>after.tasks.some(row=>row.id===id&&!row.runtimeBusy)))return{taskId:task.id,reviewerTaskIds:ids,stopped:true};break;}
  case 'code.runtime.options':if(Object.entries(p.runOptions).every(([key,value])=>task?.runOptions?.[key]===value))return{taskId:task.id,runOptions:task.runOptions};break;
  case 'code.runtime.connect':if(after.runtime?.permissionVerified===true&&after.runtime.transport===p.transport&&after.runtime.fullAccess===p.fullAccess)return{taskId:task?.id??null,sessionId:after.runtime.sessionId??null,transport:after.runtime.transport,fullAccess:after.runtime.fullAccess};break;
  case 'code.runtime.disconnect':if(after.runtime?.permissionVerified===false&&after.runtime.cleanup==='confirmed')return{taskId:task?.id??null,disconnected:true,cleanup:'confirmed'};break;
  case 'code.runtime.access':if(task?.id===p.taskId&&after.runtime?.permissionVerified&&after.runtime.fullAccess===p.fullAccess)return{taskId:p.taskId,fullAccess:p.fullAccess,sessionId:after.runtime.sessionId};break;
  case 'code.runtime.models':if(Array.isArray(after.runtime?.modelCatalog?.models))return projectCodeRead('code.runtime.models',after.runtime.modelCatalog);break;
  case 'code.runtime.input':{
   const receipt=after.runtime?.inputResponse;
   if(p.operation!=='engage'&&receipt?.commandId!==before.runtime?.inputResponse?.commandId&&receipt?.sessionId===p.sessionId&&receipt.userInputId===p.userInputId&&receipt.turnId===p.turnId&&receipt.operation===p.operation&&receipt.status==='accepted'&&equal(receipt.submittedAnswers??[],p.answers??[]))return{taskId:p.taskId,commandId:receipt.commandId,sessionId:p.sessionId,userInputId:p.userInputId,turnId:p.turnId,operation:p.operation,status:'accepted'};break;
  }
  case 'code.session.compact':{const receipt=after.runtime?.compaction;if(receipt?.commandId!==before.runtime?.compaction?.commandId&&receipt?.sessionId===p.sessionId&&receipt.turnId===p.turnId&&['accepted','noop'].includes(receipt.admission))return{taskId:p.taskId,sessionId:p.sessionId,turnId:p.turnId,commandId:receipt.commandId,admission:receipt.admission,status:receipt.status};break;}
  case 'code.session.recover':if(p.choice==='fresh'&&!task?.nativeSession&&after.runtime?.cleanup==='confirmed')return{taskId:task.id,choice:'fresh',sessionId:null};if(p.choice==='continue'&&task?.nativeSession?.status==='ready'&&task.nativeSession.seeded)return{taskId:task.id,choice:p.choice,sessionId:task.nativeSession.id};break;
  case 'code.message.steer':case 'code.queue.steer':{
   const receipt=task?.steeringReceipts?.find(row=>row.turnId===p.expectedTurnId&&row.status==='accepted'&&!before.task?.steeringReceipts?.some(old=>old.commandId===row.commandId));
   if(receipt&&(operation.method==='code.message.steer'||!task.promptQueue?.some(row=>row.id===p.id)))return{taskId:task.id,commandId:receipt.commandId,turnId:receipt.turnId,status:receipt.status,...(p.id?{queuedId:p.id}:{})};break;
  }
  case 'code.queue.send':case 'code.queue.resume':{
   const queuedId=p.id??before.task?.promptQueue?.[0]?.id,receipt=task?.executionReceipts?.find(row=>row.acceptance==='accepted'&&!before.task?.executionReceipts?.some(old=>old.id===row.id));
   if(queuedId&&receipt&&!task.promptQueue?.some(row=>row.id===queuedId))return{taskId:task.id,queuedId,receiptId:receipt.id,runId:receipt.runId,acceptance:'accepted'};break;
  }
  case 'code.workflow.queue':{const review=admitted.get(operation)?.reviewedWorkflow,w=review?.workflows.find(row=>row.id===p.workflowId),receipt=task?.workflowReceipts?.find(row=>row.id===p.id),prior=before.task?.promptQueue??[],items=(task?.promptQueue??[]).slice(prior.length);let prompts;try{prompts=workflowPrompts(w,p.objective);}catch{break;}if(receipt&&task.queuePaused===true&&task.queueHold===true&&equal((task.promptQueue??[]).slice(0,prior.length),prior)&&items.length===prompts.length&&items.every((row,i)=>row.text===prompts[i].text&&row.mode==='chat'&&equal(row.files,[])&&equal(row.images,[])&&row.runOptions?.budget===prompts[i].budget&&equal(row.requiredChecks??[],prompts[i].requiredChecks??[])&&row.workflow?.id===p.id&&row.workflow?.index===i&&row.workflow?.total===prompts.length)&&equal(before.drafts,after.drafts))return{taskId:task.id,workflowId:p.workflowId,requestId:p.id,digest:receipt.digest,queuedIds:items.map(row=>row.id)};break;}
  case 'code.context.recent.preference':if(task?.recentContext?.autoPrepare===p.enabled)return{taskId:task.id,enabled:p.enabled};break;
  case 'code.context.recent.remove':if(task?.recentContext?.stagedDigest===null)return{taskId:task.id,stagedDigest:null};break;
  case 'code.context.recent.prepare':if(task?.recentContext?.prepared?.count===p.count&&task.recentContext.prepared.digest)return{taskId:task.id,prepared:structuredClone(task.recentContext.prepared)};break;
  case 'code.context.recent.stage':if(task?.recentContext?.stagedDigest===p.digest)return{taskId:task.id,digest:p.digest};break;
  case 'code.work.stop':if(before.workActivity?.some(row=>row.id===p.id&&row.taskId===p.taskId&&row.controlId===p.controlId)&&!after.workActivity?.some(row=>row.id===p.id)&&after.tasks.some(row=>row.id===p.taskId&&!row.runtimeBusy))return{taskId:p.taskId,id:p.id,controlId:p.controlId,stopped:true};break;
  case 'code.message.send':{
   const receipt=task?.executionReceipts?.find(row=>!before.task?.executionReceipts?.some(old=>old.id===row.id)&&row.acceptance==='accepted');
   if(receipt)return{taskId:task.id,receiptId:receipt.id,runId:receipt.runId,acceptance:'accepted'};
   if(task?.mode!=='muse'){const message=task?.messages?.find(row=>row.role==='user'&&row.text===p.text&&!before.task?.messages?.some(old=>old.id===row.id));if(message)return{taskId:task.id,messageId:message.id,acceptance:'local-journal'};}break;
  }
  case 'code.workflow.save':{const saved=after.workflows?.find(row=>row.id===p.workflow.id);if(isDeepStrictEqual(saved,p.workflow))return{workflowId:saved.id};break;}
  case 'code.workflow.delete':if(!after.workflows?.some(row=>row.id===p.id))return{workflowId:p.id,deleted:true};break;
  case 'code.sidebar.move':{
   const reviewed=admitted.get(operation)?.reviewedSidebar;if(reviewed&&!equal(after.sidebarOrder,reviewed.orders))break;
   const row=after.tasks.find(row=>row.id===p.id);
   if(p.kind==='chat'&&((p.section==='pinned'&&row?.pinned)||(p.section==='recents'&&row?.pinned===false)||(p.section==='project'&&row?.projectId===p.projectId)))return{id:p.id,kind:p.kind,section:p.section,projectId:row.projectId};
   if(p.kind==='project'&&after.sidebarOrder?.projects?.includes(p.id))return{id:p.id,kind:p.kind,section:p.section};break;
  }
  case 'code.activity.mark':if(p.ids.every(id=>after.activityInbox?.some(row=>row.id===id&&(p.read?row.readAt!==null:row.readAt===null))))return{ids:p.ids,read:p.read};break;
  case 'code.queue.enabled':if(task?.id===p.taskId&&task.queueEnabled===p.enabled)return{taskId:task.id,enabled:task.queueEnabled};break;
  case 'code.queue.add':{const review=admitted.get(operation)?.reviewedQueue,draft=review?.draft??p,rows=task?.promptQueue??[],prior=before.task?.promptQueue??[],added=rows.filter(row=>!prior.some(old=>old.id===row.id));if(added.length===1&&added[0].text===p.text.trim()&&equal(added[0].files??[],draft.files??[])&&equal(added[0].images??[],draft.images??[])&&equal(added[0].annotations??[],draft.annotations??[])&&(!review||added[0].mode===(draft.mode??'chat')&&task.queuePaused===true&&task.queueHold===true&&rows.length===prior.length+1&&equal(rows.slice(0,-1),prior)&&after.drafts?.[task.projectId+':'+task.id]===undefined))return{taskId:task.id,queuedId:added[0].id,revision:added[0].revision??0};break;}
  case 'code.queue.move':{const rows=task?.promptQueue??[],index=rows.findIndex(row=>row.id===p.id);if(index>=0&&(p.beforeId===null?index===rows.length-1:rows[index+1]?.id===p.beforeId))return{taskId:task.id,queuedId:p.id,beforeId:p.beforeId};break;}
  case 'code.queue.beginEdit':{
   const row=task?.promptQueue?.find(item=>item.id===p.id);
   if(task?.id===p.taskId&&task.queuePaused===true&&task.queueHold===true&&row&&(row.revision??0)===p.expectedRevision&&equal(task.promptQueue,before.task?.promptQueue))return{taskId:task.id,paused:true,queuedId:row.id};
   break;
  }
  case 'code.queue.pause':if(task?.queuePaused===true&&task.queueHold===true)return{taskId:task.id,paused:true};break;
  case 'code.queue.edit':{const row=task?.promptQueue?.find(row=>row.id===p.id);if(row?.text===p.text.trim()&&row.mode===p.mode&&(row.revision??0)>p.expectedRevision)return{taskId:task.id,queuedId:row.id,revision:row.revision};break;}
  case 'code.queue.remove':if(!task?.promptQueue?.some(row=>row.id===p.id))return{taskId:task.id,queuedId:p.id,removed:true};break;
  case 'code.chat.side':case 'code.queue.side':case 'code.chat.fork':if(task?.id!==before.task?.id&&!before.tasks.some(row=>row.id===task?.id)&&task?.projectId===p.target.projectId&&(operation.method!=='code.chat.fork'||before.task?.nativeSession?.transport!=='msp'||task.forkReceipts?.some(row=>row.status==='released'&&row.childSessionId===task.nativeSession?.id&&row.childSessionId!==before.task.nativeSession.id)))return{projectId:task.projectId,taskId:task.id,sourceTaskId:p.taskId??p.target.taskId,relation:task.chatRelation?.kind??null};break;
  case 'code.refresh':if(task?.revision)return{taskId:task.id,revision:task.revision};if(after.activeProject)return{projectId:after.activeProject.id};break;
  case 'code.draft.save':{const value=after.drafts?.[p.owner.projectId+':'+(p.owner.taskId??'new')]??null;const empty=!p.text&&!p.files.length&&!p.images.length&&!p.annotations.length;if(empty&&value===null||value&&value.text===p.text&&value.mode===p.mode&&JSON.stringify(value.files??[])===JSON.stringify(p.files)&&JSON.stringify(value.images??[])===JSON.stringify(p.images)&&JSON.stringify(value.annotations??[])===JSON.stringify(p.annotations))return{owner:p.owner,draft:value};break;}
  case 'code.error.clear':if(after.error===null)return{cleared:true};break;
 }
 return null;
}
export function outcomeForBoundCode(operation,before,after,directResult){
 if(operation.method==='code.checkpoint.restore'&&!after.error){
  const p=operation.params,last=directResult?.operations?.[0];
  if(directResult?.revision===after.task?.revision&&Array.isArray(directResult.files)&&p.paths.every(path=>!directResult.files.some(row=>row.path===path))&&last?.status==='completed'&&last.completed===p.paths.length&&last.total===p.paths.length)return{dispatch:'started',outcome:'applied',value:{taskId:p.taskId,checkpointId:p.id,revision:directResult.revision,paths:p.paths}};
 }

 if(!after.error&&operation.method==='code.review.mark'){
  const p=operation.params,row=directResult?.files?.find(row=>row.path===p.path);
  if(directResult?.taskId===p.taskId&&directResult.runId===p.runId&&directResult.revision===p.revision&&row?.reviewed===p.reviewed)return{dispatch:'started',outcome:'applied',value:{taskId:p.taskId,runId:p.runId,revision:p.revision,path:p.path,reviewed:p.reviewed}};
 }
 if(!after.error&&operation.method==='code.context.handoff'){
  const p=operation.params,receipt=directResult?.handoffReceipts?.find(row=>row.id===p.id),item=directResult?.promptQueue?.find(row=>row.handoff?.id===p.id&&row.handoff.sourceTaskId===p.sourceTaskId);
  if(directResult?.id===p.targetTaskId&&receipt&&item)return{dispatch:'started',outcome:'applied',value:{sourceTaskId:p.sourceTaskId,targetTaskId:p.targetTaskId,requestId:p.id,digest:receipt.digest,queuedId:item.id}};
 }
 if(operation.method==='code.import.prepare'&&typeof directResult?.token==='string'&&/^[a-f0-9]{64}$/.test(directResult.sourceDigest)&&Array.isArray(directResult.conversations))return{dispatch:'started',outcome:'applied',value:projectCodeRead(operation.method,directResult)};
 if(operation.method==='code.import.confirm'&&Number.isSafeInteger(directResult?.imported)&&directResult.imported===directResult.ids?.length&&directResult.preview?.token===operation.params.token)return{dispatch:'started',outcome:'applied',value:projectCodeRead(operation.method,directResult)};
 if(operation.method==='code.import.remove'&&directResult?.id===operation.params.id&&directResult.removed===true)return{dispatch:'started',outcome:'applied',value:{id:directResult.id,removed:true}};
 if(operation.method==='code.import.discard'&&directResult?.token===operation.params.token&&directResult.discarded===true)return{dispatch:'started',outcome:'applied',value:{token:directResult.token,discarded:true}};
 if(!after.error&&operation.method==='code.actions.save'){
  const definition=operation.params.definition,row=directResult?.actions?.find(row=>row.id===definition.id);
  if(row&&['name','cwd','commands','timeoutSeconds'].every(key=>JSON.stringify(row[key])===JSON.stringify(definition[key])))return{dispatch:'started',outcome:'applied',value:{actionId:row.id,revision:directResult.revision}};
 }
 if(!after.error&&['code.worktree.create','code.worktree.recover','code.worktree.archive','code.worktree.restore'].includes(operation.method)){
  const p=operation.params,selected=after.activeProject?.worktree;
  const row=directResult?.items?.find(item=>['code.worktree.create','code.worktree.recover'].includes(operation.method)?item.id===selected?.id&&item.branch===p.branch:item.id===p.id);
  const valid=row&&(operation.method==='code.worktree.archive'?row.status==='archived':operation.method==='code.worktree.restore'?row.status==='ready':row.available===true);
  if(valid)return{dispatch:'started',outcome:'applied',value:{projectId:after.activeProject.id,worktreeId:row.id,branch:row.branch,status:row.status}};
 }
 if(after.error)return unknownCodeOutcome(new Error(after.error));const value=evidenceForBoundCode(operation,before,after);
 return value===null?unknownCodeOutcome():{dispatch:'started',outcome:'applied',value};
}
