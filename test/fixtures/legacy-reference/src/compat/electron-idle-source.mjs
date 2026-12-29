// Private same-process composition over the original controller and held fixture
// owner. This is not H3 transport/ACK evidence or an externally supplied lease.
import {randomUUID} from 'node:crypto';
import {isDeepStrictEqual} from 'node:util';
export function createElectronIdleSource({controller,observe,session}) {
 let revision=0n,serial=0,closed=false,lease=null;
 // The ordinary UI publishes a completed refresh every five seconds, even
 // when its state is unchanged. Count source changes, not notifications.
 // Retain each changed publication so A -> B -> A cannot reuse a revision.
 const readState=controller.getState.bind(controller); // before the renderer history projection wraps getState
 let prior=null;
 const capture=state=>{
  const selection=controller.readCodeSelection();
  const draftRevision=selection.target?.taskId?controller.readCodeDraftRevision(selection.target):null;
  return structuredClone({state,selection,draftRevision});
 };
 const observeState=state=>{
  const next=capture(state);
  if(prior!==null&&!isDeepStrictEqual(prior,next)){
   if(revision===18446744073709551615n){throw Error('Electron idle source revision exhausted.');}
   revision++;
  }
  prior=next;
 };
 observeState(readState());
 const off=controller.subscribe(state=>observeState(state));
 const check=()=>{if(closed)throw Error('Electron idle source closed.');};
 const codeRevision=()=>{check();observeState(readState());check();return revision.toString();};
 async function prepare(){
  check();const before=codeRevision(),observation=await observe();check();
  if(before!==codeRevision())throw Error('Electron idle source changed during observation.');
  return {observation,codeRevision:before};
 }
 async function operation(method,params){
  check();
  if(method==='idleStart'){
   if(lease)throw Error('Electron idle source already started.');
   const {observation}=await prepare();
   lease=Object.freeze({leaseId:randomUUID(),sourceOwnerEpoch:observation.sourceOwner.id,
    storeGeneration:observation.historyRevision.storeGeneration,targets:[observation.target]});
  }
  if(!lease)throw Error('Electron idle source has no original session.');
  const receipt=await session.operation(method,{lease,params,codeRevision});check();
  return {sourceSerial:++serial,receipt};
 }
 return Object.freeze({prepare,start:params=>operation('idleStart',params),
  observe:sessionId=>operation('idleObserve',{sessionId}),end:sessionId=>operation('idleEnd',{sessionId}),
  stop(){if(!closed){closed=true;session.stop();off();}}});
}
