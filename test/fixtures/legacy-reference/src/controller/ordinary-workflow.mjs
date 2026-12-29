import {isDeepStrictEqual} from 'node:util';
import {validateWorkflow,workflowPrompts} from '../shared/workflows.mjs';
import {codeError} from '../shared/native-code-protocol.mjs';
const stale=()=>{throw codeError('stale','Review the current workflow library and queue first.');};
const settings=t=>({mode:t?.mode,archived:t?.archived,queueEnabled:t?.queueEnabled,queuePaused:t?.queuePaused,queueHold:t?.queueHold,runOptions:t?.runOptions});
export function captureOrdinaryWorkflowReview(state,selection,supported){
 if(!supported||!selection?.target||!Array.isArray(state.workflows)||state.workflows.length>30)return null;
 try{if(state.workflows.some(row=>!isDeepStrictEqual(validateWorkflow(row),row)))return null;}catch{return null;}
 const task=state.task;
 const value={owner:structuredClone(selection.target),selection:selection.selection,workflows:structuredClone(state.workflows),items:structuredClone(task?.promptQueue??[]),settings:structuredClone(settings(task))};
 return Buffer.byteLength(JSON.stringify(value))<=512*1024?value:null;
}
export function assertOrdinaryWorkflowReview(method,p,review,state,selection,supported){
 if(!review||typeof review.assertCurrent!=='function'||review.assertCurrent()!==true||!supported||!selection?.target||selection.selection!==review.selection||p.expected.selection!==review.selection||selection.target.projectId!==review.owner.projectId||selection.target.taskId!==review.owner.taskId||p.target.projectId!==review.owner.projectId||p.target.taskId!==review.owner.taskId||!isDeepStrictEqual(state.workflows,review.workflows))stale();
 if(method==='code.workflow.save'){
  let canonical;try{canonical=validateWorkflow(p.workflow);}catch{throw codeError('invalid','Invalid workflow.');}
  if(!isDeepStrictEqual(canonical,p.workflow))throw codeError('invalid','Review the exact supported workflow fields.');
  if(!review.workflows.some(w=>w.id===p.workflow.id)&&review.workflows.length>=30)throw codeError('capacity','Workflow library is full.');
 }else if(method==='code.workflow.delete'){
  if(!review.workflows.some(w=>w.id===p.id))stale();
 }else if(method==='code.workflow.queue'){
  const task=state.task,w=review.workflows.find(w=>w.id===p.workflowId);
  if(!w||!task||task.id!==p.taskId||task.id!==review.owner.taskId||task.projectId!==review.owner.projectId||state.executionAdmission?.automaticQueue!==false||!isDeepStrictEqual(task.promptQueue??[],review.items)||!isDeepStrictEqual(settings(task),review.settings))stale();
  if(task.mode!=='muse'||task.archived||task.queueEnabled===false||task.queuePaused!==true||state.runtime?.permissionVerified===true||state.runtime?.cleanup!=='confirmed')throw codeError('unavailable','Open a disconnected Muse chat and review its paused queue.');
  if(task.workflowReceipts?.some(row=>row.id===p.id))throw codeError('stale','This workflow request was already recorded.');
  let prompts;try{prompts=workflowPrompts(w,p.objective);}catch{throw codeError('invalid','Invalid workflow objective.');}
  if(p.objective!==p.objective.trim()||review.items.length+prompts.length>5)throw codeError('capacity','The paused queue cannot hold all phases.');
 }else stale();
}
