import {retainedActionClient} from './native-retained-code-action.mjs';
import {validateRestrictedGoalContinueResponse} from './native-ordinary-code-protocol.mjs';

// This client negotiates only the independently reviewed, single-use native
// goal owner. The ordinary worker continues to deny autonomous goals.
export function createRestrictedGoalClient(options){
 return retainedActionClient({...options,method:'code.goal.continue',
  grant:'code.ordinary.restricted.goal-continue.v1',restricted:true,
  validateReply:validateRestrictedGoalContinueResponse,
  validateEvidence:(v,p)=>v.taskId===p.target.taskId&&v.armed===true&&
   v.maxRounds===p.maxRounds&&Number.isSafeInteger(v.deadline)&&v.deadline>0&&
   typeof v.driverId==='string'&&v.driverId.length>0});
}
