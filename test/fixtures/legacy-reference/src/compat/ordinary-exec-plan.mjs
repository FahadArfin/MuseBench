import {execPlanPresentation,execChatPresentation,execTerminalFailure} from '../runtime/exec.mjs';
import {randomUUID} from 'node:crypto';
import {assertDefaultCliWorkspace} from './ordinary-exec-session.mjs';

const fields=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).sort().join(',')===[...keys].sort().join(',');
const id=value=>typeof value==='string'&&value.length>0&&value.length<=512&&!/[\x00-\x1f\x7f]/.test(value);
const identities=['nativeSessionId','commandId','runId'];
const activeFields=['promptId','sessionId','phase'];
const terminalFields=['projectId','taskId','selection','root','sessionId','promptId',...identities,'modelId','providerId','inputAccepted','text','terminal','reason','usage','activity','cleanup','exitCode'];
const failure=()=>Error('The selected native turn could not be confirmed.');
const notSent=()=>Object.assign(Error('The selected request was not submitted.'),{inputAdmission:'not-sent'});

// Project native observations through the same runtime subscription used by exec.
// The local message key follows exec.mjs. Native process, command and run IDs must
// come from the actual observer and can only be filled in once.
export async function runOrdinaryExecTurn(binding,params,read,apply,owns,mode){
 try{await assertDefaultCliWorkspace(binding,params.root);if(!owns())throw failure();}catch{throw notSent();}
 let spawned=false,invalid=false,accepted=false;
 const observed={nativeSessionId:null,commandId:null,runId:null};
 const messageId=randomUUID();
 function observe(value){
  if(typeof value.inputAccepted!=='boolean'||accepted&&!value.inputAccepted)throw failure();
  for(const key of identities){
   if(value[key]!==null&&!id(value[key])||observed[key]!==null&&value[key]!==observed[key])throw failure();
  }
  for(const key of identities)observed[key]=value[key];
  accepted=value.inputAccepted;
 }
 const event=value=>{
  try{
   if(invalid||!owns()||value?.promptId!==params.promptId||value.sessionId!==params.sessionId)throw failure();
   if(value.phase==='spawned'&&!spawned&&fields(value,activeFields)){
    spawned=true;
    apply({status:'running',reason:null,runId:null,commandId:null,nativeSessionId:null,modelId:null,providerId:null,inputAccepted:false,modelCatalog:undefined,
     ...(mode==='plan'?execPlanPresentation(params.runOptions):execChatPresentation(params.runOptions)),failureCode:null,
     liveVerified:false,usage:null,skills:[],messages:[],activity:{items:[],truncated:false},ownedRunIds:[],shellResults:[],cleanup:'pending'});
    return;
   }
   if(!spawned||value.phase!=='observed'||!fields(value,[...activeFields,...identities,'inputAccepted']))throw failure();
   observe(value);
   apply({...observed,inputAccepted:accepted});
  }catch(error){invalid=true;throw error;}
 };
 try{
  const result=await read(params,event);
  await assertDefaultCliWorkspace(binding,params.root);
  const queueKeys=params.queuedId===undefined?[]:['queuedId','queuedRevision'];
  if(!spawned||invalid||!owns()||!fields(result,[...terminalFields,...queueKeys])||
     ['projectId','taskId','selection','root','sessionId','promptId',...queueKeys].some(key=>result[key]!==params[key]))throw failure();
  observe(result);
  const {terminal,reason,text,modelId,providerId,usage,activity}=result;
  if(!['completed','failed','cancelled','uncertain','blocked'].includes(terminal)||result.cleanup!=='confirmed'||
     result.exitCode!==null&&!Number.isSafeInteger(result.exitCode)||reason!==null&&(typeof reason!=='string'||reason.length>200000)||
     modelId!==null&&!id(modelId)||providerId!==null&&!id(providerId)||typeof text!=='string'||text.length>200000||
     usage!==null&&(!usage||typeof usage!=='object'||Array.isArray(usage))||!fields(activity,['items','truncated'])||
     !Array.isArray(activity.items)||activity.items.length>120||typeof activity.truncated!=='boolean')throw failure();
  const success=terminal==='completed'&&accepted&&identities.every(key=>id(result[key]))&&providerId==='meta'&&id(modelId)&&result.exitCode===0&&!!text&&(!params.runOptions.model||modelId===params.runOptions.model);
  const uncertain=terminal==='uncertain'||terminal==='blocked'||terminal==='completed'&&!success||!accepted||identities.some(key=>!id(result[key]))||
   (!!params.runOptions.model&&!!modelId&&params.runOptions.model!==modelId);
  const status=uncertain?'uncertain':terminal;
  const failureFields=uncertain?{reason:'The native turn outcome could not be confirmed.',failureCode:'protocol'}:success?{reason:null,failureCode:null}:execTerminalFailure(reason);
  const messages=!uncertain&&text&&id(result.runId)?[{id:messageId,kind:'agentMessage',text,status:success?'completed':'failed',phase:'answer'}]:[];
  apply({...observed,status,...failureFields,inputAccepted:uncertain&&!accepted?undefined:accepted,modelId,providerId,
   liveVerified:success,permissionVerified:!uncertain,usage,activity,messages,ownedRunIds:result.runId?[result.runId]:[],cleanup:'confirmed'});
  return {known:!uncertain,accepted,runId:result.runId};
 }catch(error){
  if(!spawned&&error?.code==='stale')throw notSent();
  apply({...observed,status:'uncertain',reason:'The native turn outcome could not be confirmed.',failureCode:'protocol',inputAccepted:accepted,liveVerified:false,permissionVerified:false,cleanup:'unconfirmed'});
  return {known:false,accepted,runId:observed.runId};
 }
}
