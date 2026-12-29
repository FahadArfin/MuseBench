import {retainedActionClient} from './native-retained-code-action.mjs';
import {validateRetainedCompactionResponse} from './native-ordinary-code-protocol.mjs';
export function createRetainedCompactionClient(options){
  return retainedActionClient({...options,method:'code.session.compact',grant:'code.ordinary.retained.compact.v1',
    validateReply:validateRetainedCompactionResponse,validateEvidence:(v,p)=>v.turnId===p.turnId&&
      ['accepted','noop'].includes(v.admission)&&typeof v.status==='string'&&v.status.length>0});
}
