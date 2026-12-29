import {retainedActionClient} from './native-retained-code-action.mjs';
import {validateOrdinaryCodeResponse} from './native-ordinary-code-protocol.mjs';
export function createRetainedChatForkClient(options){
  return retainedActionClient({...options,method:'code.chat.fork',grant:'code.ordinary.retained.fork.v1',commandReceipt:false,
    validateReply:(v,g)=>validateOrdinaryCodeResponse(v,g,'ordinary-code-v1'),validateEvidence:(v,p)=>
      v.projectId===p.target.projectId&&v.sourceTaskId===p.taskId&&v.taskId!==p.taskId&&v.relation==='fork'});
}
