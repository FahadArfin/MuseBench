import {isDeepStrictEqual} from 'node:util';
import {codeError,CODE_PAGE_BYTES} from '../shared/native-code-protocol.mjs';
const stale=()=>{throw codeError('stale','Review the completed original reviewer and empty parent draft again.');};
const same=(a,b)=>a?.projectId===b?.projectId&&a?.taskId===b?.taskId;
export function captureReviewerIntegration(state,selection,section,parent){
 const task=state.task,contract=task?.reviewContract,answer=task?.messages?.findLast(m=>m.role==='assistant'),receipt=task?.executionReceipts?.[0],shown=section?.items?.length===1&&section.nextCursor===null?section.items[0]:null;
 if(!task||!same(selection.target,{projectId:task.projectId,taskId:task.id})||!contract||contract.integratedAt||!shown||!isDeepStrictEqual(shown.reviewContract,contract)||!task.runtimeComplete||receipt?.result!=='completed'||receipt.phase!=='settled'||!answer||answer.contextTruncated||typeof answer.text!=='string'||!answer.text||!parent?.idle||parent.task.id!==contract.parentTaskId||parent.task.projectId!==contract.parentProjectId||parent.task.archived||parent.draft?.text||parent.draft?.files?.length||parent.draft?.images?.length||parent.draft?.annotations?.length)return null;
 const record={owner:structuredClone(selection.target),selection:selection.selection,contract:structuredClone(contract),answer:structuredClone(answer),receipt:structuredClone(receipt),parent:structuredClone(parent),runtimeComplete:true};return Buffer.byteLength(JSON.stringify(record))<=CODE_PAGE_BYTES?record:null;
}
export function assertReviewerIntegration(params,review,state,selection,parent){
 const task=state.task,answer=task?.messages?.findLast(m=>m.role==='assistant');
 if(!review||review.assertCurrent()!==true||!same(review.owner,selection.target)||selection.selection!==review.selection||!same(params.target,review.owner)||params.expected.selection!==review.selection||params.taskId!==review.owner.taskId||!task?.runtimeComplete||!isDeepStrictEqual(task.reviewContract,review.contract)||!isDeepStrictEqual(answer,review.answer)||!isDeepStrictEqual(task.executionReceipts?.[0],review.receipt)||!isDeepStrictEqual(parent,review.parent))stale();
 if(state.executionAdmission?.policy!=='ordinary-code-only-v1'||state.executionAdmission.automaticQueue!==false||state.runtime?.permissionVerified||state.runtime?.pending||state.runtime?.cleanup!=='confirmed'||!parent?.idle)throw codeError('unavailable','Disconnect the reviewer and parent before integration.');
}
