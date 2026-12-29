import {isDeepStrictEqual} from 'node:util';
import {codeError,CODE_PAGE_BYTES} from '../shared/native-code-protocol.mjs';
import {projectCodeRead} from '../compat/rust-code-projection.mjs';

const sameOwner=(a,b)=>!!a&&!!b&&a.projectId===b.projectId&&a.taskId===b.taskId;
const complete=value=>!value||typeof value!=='object'||value.kind!=='contentRef'&&value.truncated!==true&&value.shortened!==true&&Object.values(value).every(complete);
const stale=()=>{throw codeError('stale','Read the complete current captured run before changing review marks or preparing feedback.');};

// Retain only one bounded original capture, after its exact complete projection
// has been returned. Pending/missing captures remain visible but confer no action.
export function captureOrdinaryRunReview(source,selection,response){
 if(!selection.target?.taskId||source?.taskId!==selection.target.taskId||source.status!=='complete'
  ||!complete(response)||Buffer.byteLength(JSON.stringify(source))>CODE_PAGE_BYTES
  ||!isDeepStrictEqual(response,projectCodeRead('code.review.run',source)))return null;
 return{owner:structuredClone(selection.target),selection:selection.selection,source:structuredClone(source)};
}

export function assertOrdinaryRunReview(params,review,selection,current){
 if(!review||typeof review.assertCurrent!=='function'||review.assertCurrent()!==true
  ||!sameOwner(review.owner,selection.target)||selection.selection!==review.selection
  ||params.taskId!==review.owner.taskId||params.runId!==review.source.runId||params.revision!==review.source.revision
  ||params.target&&!sameOwner(params.target,review.owner)||params.expected&&params.expected.selection!==review.selection
  ||!isDeepStrictEqual(current,review.source))stale();
 const row=review.source.files.find(row=>row.path===params.path);
 if(!row||row.stale)stale();
 return row;
}

export function assertOrdinaryReviewIdle(state,idle){
 const policy=state.executionAdmission;
 if(idle!==true||!state.task||state.task.archived||policy?.policy!=='ordinary-code-only-v1'
  ||policy.automaticQueue!==false||policy.goalContinuation!==false||policy.externalChecks!==false)
  throw codeError('unavailable','Local review requires an idle selected task with automatic execution disabled.');
}
