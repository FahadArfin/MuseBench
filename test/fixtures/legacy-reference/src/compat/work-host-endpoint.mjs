import {identifier,HostError} from '../shared/native-host-protocol.mjs';
import {validateWorkRequest,WORK_INLINE_BYTES} from '../shared/native-work-protocol.mjs';

// Only the inherited native pipe has this namespace. Page/editor grants never
// enter this envelope; the host creates and retains its native owner internally.
export function validateWorkEnvelope(value,generation){
 if(value.protocol!==2||value.generation!==generation||value.kind!=='domain.request'||value.domain!=='work'||Object.keys(value).some(k=>!['protocol','generation','kind','domain','requestId','method','params'].includes(k)))throw new HostError('rejected','Invalid Work envelope.');
 identifier(value.requestId,'request ID');
 validateWorkRequest(value.method,value.params);
 if(Buffer.byteLength(JSON.stringify(value.params))>WORK_INLINE_BYTES)throw new HostError('rejected','Work inline request exceeds its budget.');
 return value;
}
export function workHostError(error){
 const raw=error?.code;
 const code=raw==='CONFLICT'?'conflict':['rejected','denied','stale','conflict','unknown','unavailable'].includes(raw)?raw:'rejected';
 return {code,message:code==='unknown'?'Work outcome is unknown. Inspect current state before another action.':code==='conflict'?'Work revision changed. Read the current item.':'Work operation unavailable or rejected.',...(code==='conflict'&&Number.isSafeInteger(error.currentRevision)&&error.currentRevision>=0?{currentRevision:error.currentRevision}:{})};
}
export function createWorkHostEndpoint({adapter,generation}){
 identifier(generation,'generation');
 const owner=adapter.registerOwner({ownerId:'native-work-shell',role:'native'});
 let closed=false,closing;
 return {
  request(request){
   validateWorkEnvelope(request,generation);
   if(closed)throw new HostError('rejected','Work host is closing.');
   return adapter.request({...owner,requestId:request.requestId},request.method,request.params);
  },
  subscribe(listener){return adapter.subscribeInvalidations(event=>listener({revision:event.revision}));},
  close(){if(closing)return closing;closed=true;return closing=Promise.resolve().then(()=>adapter.close());},
 };
}
