import {retainedActionClient} from './native-retained-code-action.mjs';
import {validateRetainedSteeringResponse} from './native-ordinary-code-protocol.mjs';

export function createRetainedSteeringClient({method,...options}){
  if(!['code.message.steer','code.queue.steer'].includes(method))throw Error('Select a correction for this turn.');
  return retainedActionClient({...options,method,grant:'code.ordinary.retained.steer.v1',
    validateReply:validateRetainedSteeringResponse,validateEvidence:(v,p)=>v.turnId===p.expectedTurnId&&v.queuedId===p.id});
}
