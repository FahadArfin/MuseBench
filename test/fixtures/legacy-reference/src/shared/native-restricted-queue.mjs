import {retainedActionClient} from './native-retained-code-action.mjs';
import {validateRestrictedQueueResumeResponse} from './native-ordinary-code-protocol.mjs';
export function createRestrictedQueueResumeClient({headId,...options}){
  if(typeof headId!=='string'||!headId)throw Error('Review the queue head first.');
  return retainedActionClient({...options,method:'code.queue.resume',grant:'code.ordinary.restricted.queue-resume.v1',restricted:true,
    validateReply:validateRestrictedQueueResumeResponse,validateEvidence:(v,p)=>
      v.taskId===p.target.taskId&&v.queuedId===headId&&v.acceptance==='accepted'&&typeof v.receiptId==='string'&&v.receiptId.length>0});
}
