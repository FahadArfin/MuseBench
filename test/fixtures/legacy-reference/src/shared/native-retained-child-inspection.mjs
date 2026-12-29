import {retainedActionClient} from './native-retained-code-action.mjs';
import {validateRetainedChildInspectionResponse} from './native-ordinary-code-protocol.mjs';

export function createRetainedChildInspectionClient({childSessionId,...options}){
  if(typeof childSessionId!=='string'||!childSessionId||childSessionId.length>200)throw Error('Select a readable child session.');
  return retainedActionClient({...options,method:'code.child.inspect',grant:'code.ordinary.retained.child-inspect.v1',
    inspection:true,validateReply:validateRetainedChildInspectionResponse,validateEvidence:(v,p)=>
      v.itemId===p.itemId&&v.revision===p.revision&&v.status==='ready'&&v.childSessionId===childSessionId&&
      v.data.session.sessionId===childSessionId&&typeof v.readAt==='string'&&Number.isFinite(Date.parse(v.readAt))});
}
