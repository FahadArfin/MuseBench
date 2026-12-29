import {HostError, MAX_FRAME_BYTES, identifier} from '../shared/native-host-protocol.mjs';
import {DEFAULT_PREFERENCES, normalizePreferences} from '../ui/preferences.mjs';

const object=value=>value!==null&&typeof value==='object'&&!Array.isArray(value);
const exact=(value,fields)=>object(value)&&Object.keys(value).length===fields.length&&fields.every(key=>Object.hasOwn(value,key));
const reject=()=>{throw new HostError('rejected','Invalid native Settings operation.');};
const safeId=value=>typeof value==='string'&&/^[A-Za-z0-9][A-Za-z0-9_:./-]{0,199}$/.test(value)&&!value.includes('..');
const safeRevision=value=>Number.isSafeInteger(value)&&value>=0;
const sections=new Set(['appearance','runtime','tools','integrations','background','diagnostics']);
const statuses=new Set(['completed','denied','stale','unknown','unavailable']);
const commandFields={preference:['type','key','value'],model:['type','id','catalogDigest'],serverAction:['type','name','action','revision','catalogDigest','reviewed'],pluginAction:['type','id','action','revision','catalogDigest','reviewed'],skillActivation:['type','id','activation','catalogDigest'],background:['type','enabled'],notifications:['type','completion','attention','sound'],accountRoute:['type','destination']};
function validContext(value,generation){return exact(value,['scopeId','generation','accountGeneration','expectedRevision'])&&safeId(value.scopeId)&&value.generation===generation&&safeRevision(value.accountGeneration)&&safeRevision(value.expectedRevision);}
function validCommand(value){
 if(!object(value)||!Object.hasOwn(commandFields,value.type)||!exact(value,commandFields[value.type]))return false;
 switch(value.type){
  case 'preference':return Object.hasOwn(DEFAULT_PREFERENCES,value.key)&&normalizePreferences({[value.key]:value.value})[value.key]===value.value;
  case 'model':return safeId(value.id)&&safeId(value.catalogDigest);
  case 'serverAction':return safeId(value.name)&&safeId(value.revision)&&safeId(value.catalogDigest)&&value.reviewed===true&&['enable','disable','remove','review','login','logout'].includes(value.action);
  case 'pluginAction':return safeId(value.id)&&(value.revision===null||safeId(value.revision))&&safeId(value.catalogDigest)&&value.reviewed===true&&['enable','disable','remove'].includes(value.action);
  case 'skillActivation':return safeId(value.id)&&safeId(value.catalogDigest)&&['on','off','user-only'].includes(value.activation);
  case 'background':return typeof value.enabled==='boolean';
  case 'notifications':return ['completion','attention','sound'].every(key=>typeof value[key]==='boolean');
  case 'accountRoute':return ['muse','meta','connections'].includes(value.destination);
  default:return false;
 }
}
/** Dedicated Rust-owned Settings request on the existing protocol-2 pipe. */
export function validateSettingsEnvelope(value,generation){
 if(!exact(value,['protocol','generation','kind','domain','requestId','method','params'])||value.protocol!==2||value.generation!==generation||value.kind!=='settings.native.request'||value.domain!=='settings'||!/^settings-[1-9][0-9]*-[1-9][0-9]*$/.test(value.requestId)||Buffer.byteLength(JSON.stringify(value))>MAX_FRAME_BYTES)reject();
 const p=value.params;
 if(value.method==='snapshot'){if(!exact(p,['section'])||!sections.has(p.section))reject();}
 else if(value.method==='command'){if(!exact(p,['context','input'])||!validContext(p.context,generation)||!validCommand(p.input))reject();}
 else if(value.method==='secure'){if(!exact(p,['context','input'])||!validContext(p.context,generation)||!exact(p.input,['kind','receiptId'])||p.input.kind!=='apiKey'||!safeId(p.input.receiptId))reject();}
 else if(value.method==='close'){if(!exact(p,['requestId'])||!safeId(p.requestId))reject();}
 else reject();
 return value;
}
export function settingsHostError(error){const code=['rejected','denied','stale','unknown','unavailable'].includes(error?.code)?error.code:'rejected';return {code,message:code==='unknown'?'Settings outcome unknown. Inspect the source state before another action.':'Settings operation unavailable or rejected.'};}
function outcome(value){if(!object(value)||!statuses.has(value.status)||Object.keys(value).some(key=>!['status','revision'].includes(key))||value.status==='completed'&&!safeRevision(value.revision)||value.status!=='completed'&&Object.hasOwn(value,'revision'))return {status:'unknown'};return value;}
function closeReceipt(value){return exact(value,['ownerId','persisted','dirty','busy','confirmed','unknown'])&&value.ownerId==='settings'&&['persisted','dirty','busy','confirmed','unknown'].every(key=>typeof value[key]==='boolean')?value:{ownerId:'settings',persisted:false,dirty:false,busy:false,confirmed:false,unknown:true};}
export function createSettingsHostEndpoint({adapter,generation}){
 identifier(generation,'generation');
 if(!adapter||['snapshot','command','submitSecure','status','close'].some(key=>typeof adapter[key]!=='function'))throw new HostError('unavailable','Settings source authority required.');
 let finalClosing,closed=false,unknown=false,closingCount=0;
 const nativeCloses=new Map(),active=new Set();
 async function request(value){
  validateSettingsEnvelope(value,generation);
  const channel=value.requestId.split('-')[1];
  if(value.method==='close'){
   const previous=nativeCloses.get(channel);
   if(previous){if(previous.id!==value.params.requestId)throw new HostError('unknown','Settings close already admitted.');return previous.receipt;}
   closingCount++;
   const receipt=(async()=>{
    await Promise.allSettled([...active]);
    const state=adapter.status();
    const uncertain=unknown||state.unknown||state.busy||state.closed||closed;
    if(uncertain)unknown=true;
    return {ownerId:'settings',persisted:!uncertain,dirty:false,busy:state.busy===true,confirmed:!uncertain,unknown:uncertain};
   })().catch(()=>{unknown=true;return closeReceipt(null);}).finally(()=>{closingCount--;});
   nativeCloses.set(channel,{id:value.params.requestId,receipt});
   return receipt;
  }
  if(closed||finalClosing||nativeCloses.has(channel))return {status:'unavailable'};
  if(unknown&&value.method!=='snapshot')return {status:'unknown'};
  const p=value.params;
  const operation=(async()=>{try{
   if(value.method==='snapshot'){
    const result=await adapter.snapshot(p.section);
    if(object(result)&&safeId(result.scopeId)&&result.generation===generation&&safeRevision(result.accountGeneration)&&safeRevision(result.revision))return result;
    return outcome(result);
   }
   const result=outcome(value.method==='command'?await adapter.command(p.context,p.input):await adapter.submitSecure(p.context,p.input));
   if(result.status==='unknown')unknown=true;
   return result;
  }catch{if(value.method!=='snapshot')unknown=true;return {status:value.method==='snapshot'?'unavailable':'unknown'};}})();
  active.add(operation);
  try{return await operation;}finally{active.delete(operation);}
 }
 return {request,close(){return finalClosing??=(async()=>{await Promise.allSettled([...active,...[...nativeCloses.values()].map(x=>x.receipt)]);try{const receipt=closeReceipt(await adapter.close());unknown||=receipt.unknown||!receipt.confirmed;closed=true;return receipt;}catch{unknown=true;closed=true;return closeReceipt(null);}})();},shutdownState:()=>({blocked:unknown||closingCount>0,unknown})};
}
