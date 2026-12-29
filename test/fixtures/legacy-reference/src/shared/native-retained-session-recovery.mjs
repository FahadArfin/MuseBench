import {retainedActionClient} from './native-retained-code-action.mjs';
import {validateOrdinaryCodeResponse} from './native-ordinary-code-protocol.mjs';

export function createRetainedSessionRecoveryClient({savedSessionId,...options}){
  if(typeof savedSessionId!=='string'||!savedSessionId||savedSessionId.length>200)throw Error('Review the saved Muse session first.');
  return retainedActionClient({...options,method:'code.session.recover',grant:'code.ordinary.retained.session-recovery.v1',commandReceipt:false,
    validateReply:(response,generation)=>validateOrdinaryCodeResponse(response,generation,'ordinary-code-v1'),
    sessionMatches:(v,p)=>v.sessionId===(p.choice==='fresh'?null:savedSessionId),
    validateEvidence:(v,p)=>v.taskId===p.target.taskId&&v.choice===p.choice});
}
