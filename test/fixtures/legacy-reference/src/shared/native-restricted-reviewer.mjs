import {retainedActionClient} from './native-retained-code-action.mjs';
import {validateRestrictedReviewerResponse} from './native-ordinary-code-protocol.mjs';
export function createRestrictedReviewerClient({method,sourceRevision,reviewerIds,...options}){
  if(method==='code.reviewer.create'&&typeof sourceRevision==='string'){
    return retainedActionClient({...options,method,restricted:true,grant:'code.ordinary.restricted.reviewer-create.v1',validateReply:validateRestrictedReviewerResponse,
      validateEvidence:(v,p)=>v.taskId!==p.parentTaskId&&v.parentTaskId===p.parentTaskId&&v.sourceRevision===sourceRevision&&v.acceptance==='accepted'&&typeof v.receiptId==='string'&&v.receiptId.length>0});
  }
  if(method==='code.reviewer.cancel'&&Array.isArray(reviewerIds)&&reviewerIds.length&&reviewerIds.length<=3){
    const ids=[...reviewerIds];
    return retainedActionClient({...options,method,restricted:true,grant:'code.ordinary.restricted.reviewer-cancel.v1',validateReply:validateRestrictedReviewerResponse,
      validateEvidence:(v,p)=>v.taskId===p.target.taskId&&v.stopped===true&&Array.isArray(v.reviewerTaskIds)&&v.reviewerTaskIds.length===ids.length&&ids.every((id,i)=>v.reviewerTaskIds[i]===id)});
  }
  throw Error('Review the selected independent reviewers first.');
}
