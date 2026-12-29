// Native-owned protocol-2 leaf. No tick, arbitrary action, path or provider operation.
import {HostError,MAX_FRAME_BYTES,identifier} from '../shared/native-host-protocol.mjs';
import {validateScheduleAction} from '../shared/code-schedules.mjs';
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
const id=v=>typeof v==='string'&&/^[A-Za-z0-9][A-Za-z0-9_:./-]{0,199}$/.test(v)&&!v.includes('..');
const reject=()=>{throw new HostError('rejected','Invalid native schedule request.');};
export function validateSchedulesEnvelope(v,generation){
 if(!exact(v,['protocol','generation','kind','domain','requestId','method','params'])||v.protocol!==2||v.generation!==generation||v.kind!=='schedules.native.request'||v.domain!=='schedules'||!/^schedules-[1-9][0-9]*-[1-9][0-9]*$/.test(v.requestId)||Buffer.byteLength(JSON.stringify(v))>MAX_FRAME_BYTES)reject();
 if(v.method==='snapshot'){if(!exact(v.params,[]))reject();}
 else if(v.method==='close'){if(!exact(v.params,['requestId'])||!id(v.params.requestId))reject();}
 else if(v.method==='command'){
  const p=v.params;if(!exact(p,['context','input'])||!exact(p.context,['scopeId','generation','revision'])||!id(p.context.scopeId)||p.context.generation!==generation||!Number.isSafeInteger(p.context.revision)||p.context.revision<1)reject();
  try{validateScheduleAction(p.input);}catch{reject();}
 }else reject();return v;
}
export function schedulesHostError(error){return {code:['rejected','denied','stale','unknown','unavailable'].includes(error?.code)?error.code:'unknown',message:'Schedule operation unavailable. Review the source state; no action was retried.'};}
export function createSchedulesHostEndpoint({controller,generation}){
 identifier(generation,'generation');if(typeof controller?.readCodeSchedules!=='function'||typeof controller?.dispatchBoundSchedule!=='function')throw new HostError('unavailable','Schedule source authority required.');
 let closed=false,closing,unknown=false;const active=new Set(),closes=new Map();
 const receipt=()=>({ownerId:'schedules',persisted:!unknown,dirty:false,busy:false,confirmed:!unknown,unknown});
 function snapshot(){const s=controller.readCodeSchedules();return {status:'completed',...s,generation};}
 async function request(v){
  validateSchedulesEnvelope(v,generation);const channel=v.requestId.split('-')[1];
  if(v.method==='close'){
   const old=closes.get(channel);if(old){if(old.id!==v.params.requestId)throw new HostError('unknown','Schedule close already admitted.');return old.promise;}
   const promise=Promise.allSettled([...active]).then(receipt);closes.set(channel,{id:v.params.requestId,promise});return promise;
  }
  if(closed||closing||closes.has(channel))return {status:'unavailable'};
  if(unknown&&v.method==='command')return {status:'unknown'};
  const job=(async()=>{
   try{
    if(v.method==='snapshot')return snapshot();
    const {scopeId,revision}=v.params.context;
    const result=await controller.dispatchBoundSchedule({scopeId,revision},v.params.input);
    if(result.status==='unknown')unknown=true;
    return result.status==='completed'?{status:'completed',...result.snapshot,generation}:result;
   }catch{if(v.method==='command')unknown=true;return {status:v.method==='command'?'unknown':'unavailable'};}
  })();active.add(job);try{return await job;}finally{active.delete(job);}
 }
 return {request,close(){return closing??=(async()=>{await Promise.allSettled([...active]);closed=true;return receipt();})();},shutdownState:()=>({blocked:unknown||active.size>0,unknown})};
}
