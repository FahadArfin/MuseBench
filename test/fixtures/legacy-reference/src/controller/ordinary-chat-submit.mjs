import {codeError} from '../shared/native-code-protocol.mjs';

// The user selects the no-shell action for this turn only. A saved approval or
// durable session from another mode is never rewritten to fit this action.
export function assertOrdinaryFileChat(state,review){
 const task=state.task,runtime=state.runtime;
 if(!task||task.nativeSession||runtime?.transport!=='exec'||runtime.fullAccess!==false||
    runtime.billingSource!=='cli'||runtime.publicWebEnabled===true||task.runOptions?.approval!=='ask'||
    review?.settings?.runOptions?.approval!=='ask')
  throw codeError('unavailable','Use a restricted, independent Muse chat with default CLI billing and Ask me approvals.');
}
