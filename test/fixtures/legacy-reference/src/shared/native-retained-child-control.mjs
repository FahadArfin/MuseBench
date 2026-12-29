import {retainedActionClient} from './native-retained-code-action.mjs';
import {validateRetainedChildControlResponse} from './native-ordinary-code-protocol.mjs';

const methods=Object.freeze({
  sendMessage:'code.child.send',followupTask:'code.child.followup',readResult:'code.child.readResult',
  stop:'code.child.stop',interrupt:'code.child.interrupt',close:'code.child.close',reopen:'code.child.reopen',
  retry:'code.child.retry',skip:'code.child.skip',
});
export function createRetainedChildControlClient({action,...options}){
  if(!Object.hasOwn(methods,action))throw Error('Choose an action offered for this child.');
  return retainedActionClient({...options,method:methods[action],grant:'code.ordinary.retained.child-control.v1',
    validateReply:validateRetainedChildControlResponse,
    validateEvidence:(value,p)=>value.itemId===p.itemId&&value.revision===p.revision&&value.action===action&&
      value.childId===p.childId&&value.attempt===p.attempt});
}
