import {retainedActionClient} from './native-retained-code-action.mjs';
import {validateRetainedCodeInputResponse} from './native-ordinary-code-protocol.mjs';

/** Respond once to a question selected by the trusted Muse session owner. */
export function createRetainedInputClient(options){
  return retainedActionClient({...options,method:'code.runtime.input',grant:'code.ordinary.retained.input.v1',
    validateReply:validateRetainedCodeInputResponse,
    validateEvidence:(value,p)=>value.turnId===p.turnId&&value.userInputId===p.userInputId&&value.operation===p.operation});
}
