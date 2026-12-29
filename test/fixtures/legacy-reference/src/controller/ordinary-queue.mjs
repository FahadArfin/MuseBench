import {codeError} from '../shared/native-code-protocol.mjs';
export const ORDINARY_QUEUE_METHODS=Object.freeze(['code.queue.enabled','code.queue.move','code.queue.beginEdit','code.queue.edit','code.queue.remove','code.queue.pause']);
// Invoked within the original controller queue after its admission awaits. The
// private snapshot includes every unknown field; a projected/inline DTO is not
// permission to overwrite attachments, workflow metadata, or historical outcome.
export function assertOrdinaryQueueReview(method,p,review,state,selection){
 const stale=()=>{throw codeError('stale','Reload the selected saved queue before changing it.');};
 if(!ORDINARY_QUEUE_METHODS.includes(method)||!review||typeof review.assertCurrent!=='function')stale();
 if(review.assertCurrent()===false)stale();const task=state.task;
 if(!task||task.archived||task.id!==review.owner.taskId||task.projectId!==review.owner.projectId||selection.target?.taskId!==task.id||selection.target.projectId!==task.projectId||selection.selection!==review.selection||p.expected.selection!==review.selection||JSON.stringify(task.promptQueue??[])!==JSON.stringify(review.items))stale();
 if(method==='code.queue.pause')return;
 if(method==='code.queue.enabled'){if(p.taskId!==task.id||typeof p.enabled!=='boolean')stale();return;}
 if(p.taskId!==task.id)stale();
 const row=task.promptQueue.find(item=>item.id===p.id);if(!row)stale();
 if(method==='code.queue.move'){if(p.beforeId!==null&&!task.promptQueue.some(item=>item.id===p.beforeId))stale();return;}
 const revision=row.revision??0;
 if(!Number.isSafeInteger(revision)||revision<0||p.expectedRevision!==revision)stale();
 if(row.delivery==='sending')throw codeError('unavailable','This queued request is still being delivered.');
 if(method==='code.queue.beginEdit'||method==='code.queue.edit'){
  if(row.delivery==='unknown')throw codeError('unavailable','This queued request has an unknown outcome.');
  if(revision===Number.MAX_SAFE_INTEGER||!['chat','plan'].includes(row.mode)||typeof row.text!=='string'||row.text.length>16000)throw codeError('invalid','This queued prompt cannot be edited here.');
  if(method==='code.queue.beginEdit')return;
  if(task.queuePaused!==true||task.queueHold!==true)throw codeError('stale','Pause and review the saved queue before editing it.');
  if(p.mode!==row.mode||p.annotations!==undefined||typeof row.text!=='string'||typeof p.text!=='string'||!p.text.trim()||p.text!==p.text.trim())throw codeError('invalid','Only the reviewed queued text can be changed; mode and attachments are preserved.');
 }
}
