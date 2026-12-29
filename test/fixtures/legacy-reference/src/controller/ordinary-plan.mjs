import {isDeepStrictEqual} from 'node:util';
import {codeError,CODE_PAGE_BYTES} from '../shared/native-code-protocol.mjs';
import {projectCodeSection} from '../compat/rust-code-projection.mjs';

const sameOwner=(a,b)=>!!a&&!!b&&a.projectId===b.projectId&&a.taskId===b.taskId;
const fields=['id','projectId','mode','plan','criteria','planApproved','revision','acceptedRevision','runtimeComplete'];
const original=task=>Object.fromEntries(fields.filter(key=>Object.hasOwn(task,key)).map(key=>[key,structuredClone(task[key])]));
function complete(value){
 if(!value||typeof value!=='object')return true;
 if(value.kind==='contentRef'||value.truncated===true||value.shortened===true)return false;
 return Object.values(value).every(complete);
}

// A content reference, omitted page, or projection is never a review of the
// complete current task summary. Retain only bounded, private source fields.
export function captureOrdinaryPlanReview(state,selection,response){
 const owner=selection.target,task=state.task;
 if(!owner?.taskId||!task||task.archived||task.id!==owner.taskId||task.projectId!==owner.projectId
  ||response?.section!=='summary'||response.nextCursor!==null||response.items?.length!==1
  ||!sameOwner(response.target,owner)||!complete(response)||Buffer.byteLength(JSON.stringify(response))>CODE_PAGE_BYTES)return null;
 if(task.plan!==undefined&&typeof task.plan!=='string'||task.criteria!==undefined&&(!Array.isArray(task.criteria)||task.criteria.some(v=>typeof v!=='string'))||task.planApproved!==undefined&&typeof task.planApproved!=='boolean')return null;
 const expected=projectCodeSection(state,owner,'summary',undefined);
 if(!isDeepStrictEqual(response,expected))return null;
 return{owner:structuredClone(owner),selection:selection.selection,summaryRevision:expected.revision,original:original(task)};
}

// Called in the original mutation queue AFTER the final asynchronous fence and
// immediately before dispatching existing updatePlan. No provider or approval.
export function assertOrdinaryPlanReview(params,review,state,selection){
 const stale=()=>{throw codeError('stale','Reload the complete selected task summary before editing its plan.');};
 if(!review||typeof review.assertCurrent!=='function'||review.assertCurrent()!==true
  ||!sameOwner(params.target,review.owner)||!sameOwner(selection.target,review.owner)
  ||selection.selection!==review.selection||params.expected.selection!==review.selection)stale();
 const task=state.task;
 if(!task||task.archived||task.id!==review.owner.taskId||task.projectId!==review.owner.projectId
  ||!isDeepStrictEqual(original(task),review.original)
  ||projectCodeSection(state,review.owner,'summary',undefined).revision!==review.summaryRevision)stale();
}

export function assertOrdinaryPlanApproval(state,{idle,automaticQueueDisabled}){
 const task=state.task,policy=state.executionAdmission;
 if(idle!==true||automaticQueueDisabled!==true||policy?.policy!=='ordinary-code-only-v1'||policy.automaticQueue!==false||policy.goalContinuation!==false||policy.externalChecks!==false
  ||task?.mode!=='manual'||task.archived||task.planApproved===true
  ||typeof task.plan!=='string'||!task.plan.trim()||task.plan.length>16000
  ||!Array.isArray(task.criteria)||!task.criteria.length||task.criteria.length>20||task.criteria.some(v=>typeof v!=='string'||!v.trim()||v.length>1000)
  ||!Array.isArray(task.promptQueue??[])||(task.promptQueue??[]).some(row=>['sending','unknown'].includes(row.delivery))
  ||(task.promptQueue?.length&&!(task.queuePaused===true&&task.queueHold===true)))throw codeError('unavailable','Approval requires the reviewed unapproved manual plan and an idle local controller with automatic delivery disabled.');
}
