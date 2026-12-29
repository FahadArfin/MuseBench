// Native inherited-host composition only. No browser RPC, filesystem paths, or
// controller replacement. Existing Code operations remain the source authority.
import {AsyncLocalStorage} from 'node:async_hooks';
import {randomUUID} from 'node:crypto';
import {lstat,realpath} from 'node:fs/promises';
import path from 'node:path';
import {createRustCodeAdapter} from './rust-code-adapter.mjs';
import {validateCodeRequest,codeMethodDefinition,codeError} from '../shared/native-code-protocol.mjs';
const purposes=new Set(['codeImage','codeConversation']);
const same=(a,b)=>!!a&&!!b&&a.projectId===b.projectId&&a.taskId===b.taskId;
const sameOptional=(a,b)=>a===null&&b===null||same(a,b);
const key=target=>JSON.stringify([target.projectId,target.taskId]);
const id=s=>typeof s==='string'&&/^[A-Za-z0-9_-]{1,128}$/.test(s);
const fail=(message,code='stale')=>{throw codeError(code,message);};
export function createCodePlatformBinding({controller,generation,transfer,authorizeProjectDirectory,capabilities=['code.fixture.v1'],now=Date.now}){
 const registrations=new Map(),retired=new WeakSet(),assets=new Map(),previews=new Map(),leases=new Set(),pending=new Set(),unknownOwners=new Set(),actions=new Set(),scope=new AsyncLocalStorage();
 const projectGrants=new Map();
 let closing=false,closed=false,closePromise,platformClosePromise,lastRevision='0';
 function current(record){
  if(closing||closed||!record.live||!record.current()||unknownOwners.has(key(record.binding.target)))return false;
  const selected=controller.readCodeSelection();
  return same(selected.target,record.binding.target)&&selected.selection===record.binding.selection&&controller.readCodeDraftRevision(record.binding.target)===record.binding.draftRevision;
 }
 function requireCurrent(record){if(!record||!current(record))fail('The native Code action owner, draft, or selection changed.');}
 function registration(cap){const r=registrations.get(cap);requireCurrent(r);return r;}
 async function release(lease){await lease.release();leases.delete(lease);}
 async function retire(record){
  if([...assets.values()].some(a=>a.record===record)||[...previews.values()].some(p=>p.record===record)||unknownOwners.has(key(record.binding.target)))return;
  record.live=false;await transfer.revoke(record.transfer);
  for(const [cap,r]of registrations)if(r===record){registrations.delete(cap);retired.add(cap);}
 }
 const adapter=createRustCodeAdapter({controller,generation,capabilities:[...new Set([...capabilities,'code.fixture.assets'])],now,
  resolveProjectCapability:async({capability,generation:requested,owner})=>{
   const grant=projectGrants.get(capability),active=scope.getStore();
   if(!grant||!active||requested!==generation||now()>=grant.expiresAt||!sameOptional(owner,grant.target))fail('The project selection is foreign or expired.','denied');
   projectGrants.delete(capability);
   if(controller.readCodeSelection().selection!==grant.selection)fail('Project selection changed.');
   await verifyProject(grant);active.project=grant;
   return grant.path;
  },
  resolveAssetCapability:async({capability,generation:requested,owner,kind})=>{
   const active=scope.getStore(),asset=assets.get(capability),purpose=kind==='image'?'codeImage':kind==='conversation'?'codeConversation':null;
   if(!active||requested!==generation||!asset||asset.purpose!==purpose||!same(owner,asset.record.binding.target))fail('The native Code asset is foreign or already consumed.','denied');
   requireCurrent(asset.record);
   const p=active.request.params;
   if((kind==='image'&&p.assetCapability!==capability)||(kind==='conversation'&&p.sourceCapability!==capability))fail('The native Code request does not own this asset.','denied');
   active.record=asset.record;
   const lease=await transfer.claimCodeFile(asset.record.transfer,{grant:asset.grant,purpose});
   assets.delete(capability);leases.add(lease);active.lease=lease;active.record=asset.record;
   requireCurrent(asset.record);await lease.verify();
   if(now()>=lease.expiresAt)fail('The native Code asset expired.');
   if(kind==='conversation')return{sourcePath:await lease.conversationSource()};
   const bytes=await lease.readImageBytes();
   try{
    const mime=bytes.subarray(0,8).equals(Buffer.from('89504e470d0a1a0a','hex'))?'image/png':bytes[0]===255&&bytes[1]===216&&bytes[2]===255?'image/jpeg':bytes.toString('ascii',0,4)==='RIFF'&&bytes.toString('ascii',8,12)==='WEBP'?'image/webp':null;
    if(!mime)fail('Choose a PNG, JPEG or WebP image.','invalid');
    requireCurrent(asset.record);return{dataUrl:`data:${mime};base64,${bytes.toString('base64')}`};
   }finally{bytes.fill(0);}
  }});
 async function verifyProject(grant){
  if(typeof authorizeProjectDirectory!=='function')fail('Project chooser source authority unavailable.','unavailable');
  await authorizeProjectDirectory(grant.path);
  const info=await lstat(grant.path,{bigint:true});
  // Windows pathname stat reports device zero; the native owner retains the
  // directory and its ancestors. Preserve its nonzero file ID and canonical
  // path, while checking the volume whenever Node actually reports one.
  const volumeMatches=String(info.dev)===grant.volume||process.platform==='win32'&&info.dev===0n;
  if(!info.isDirectory()||info.isSymbolicLink()||!volumeMatches||info.ino<=0n||String(info.ino)!==grant.index||await realpath(grant.path)!==grant.path)fail('Selected directory identity changed.','stale');
 }
 function denied(request,error){
  const base={protocol:2,generation,kind:'response',requestId:request?.requestId,method:request?.method};
  if(codeMethodDefinition(request?.method)?.kind!=='mutation')return{...base,error:{code:error?.code??'denied',message:error?.code?error.message:'Native Code action unavailable.'}};
  return{protocol:2,generation,kind:'response',requestId:request?.requestId,method:request?.method,result:{operationId:request?.requestId,method:request?.method,target:request?.params?.target??request?.params?.owner??null,stateRevision:lastRevision,outcome:'rejected',error:{code:error?.code??'denied',message:error?.code?error.message:'Native Code action unavailable.'}}};
 }
 async function execute(request){
  try{validateCodeRequest(request,generation);}catch{return adapter.request(request);}
  if(closing||closed)return denied(request,codeError('unavailable','Native Code platform binding closed.'));
  const active={request,lease:null,record:null};
  const terminal=['code.import.confirm','code.import.discard'].includes(request.method);
  const preview=previews.get(request.params?.token);let claimedPreview=false;
  if(terminal||['code.import.read','code.import.search'].includes(request.method)){
   try{
    if(!preview)fail('Native import preview is unavailable.');requireCurrent(preview.record);
    if(terminal){if(preview.pending)fail('Native import confirmation is already pending.','denied');preview.pending=true;claimedPreview=true;}
    if(request.params.target&&!same(request.params.target,preview.record.binding.target))fail('Native import target changed.');
    await preview.lease.verify();if(now()>=preview.lease.expiresAt)fail('Native import preview expired.');
   }catch(error){if(claimedPreview)preview.pending=false;return denied(request,error);}
  }
  let response;
  try{response=await scope.run(active,()=>adapter.request(request));}
  catch(error){if(active.record)unknownOwners.add(key(active.record.binding.target));throw error;}
  let receipt=response.result;if(receipt?.stateRevision)lastRevision=receipt.stateRevision;
  const receiptOwner=active.record??(terminal?preview?.record:null);
  if(receipt?.outcome==='rejected'&&receipt?.error?.code==='unknown'){receipt={...receipt,outcome:'unknown'};response={...response,result:receipt};}
  if(receipt?.outcome==='applied'&&receiptOwner&&!current(receiptOwner)){
   receipt={...receipt,outcome:'unknown',error:{code:'unknown',message:'Native Code action owner changed after source dispatch; do not replay.'}};
   response={...response,result:receipt};
  }
  if(active.project&&receipt?.outcome==='applied'){
   try{await verifyProject(active.project);}catch{receipt={...receipt,outcome:'unknown',error:{code:'unknown',message:'Project directory identity became uncertain; do not replay.'}};response={...response,result:receipt};}
  }
  const unknown=receipt?.outcome==='unknown';
  if(claimedPreview&&!unknown)preview.pending=false;
  if(unknown&&(active.record||preview))unknownOwners.add(key((active.record??preview.record).binding.target));
  try{
  if(active.lease){
   if(request.method==='code.import.prepare'&&receipt?.outcome==='applied'&&typeof receipt.value?.token==='string'){
    const previousPreviews=[...previews.values()];previews.clear();for(const previous of previousPreviews){await release(previous.lease);await retire(previous.record);}
    previews.set(receipt.value.token,{lease:active.lease,record:active.record});
   }else if(!unknown){await release(active.lease);await retire(active.record);}
  }
  if(terminal&&receipt?.outcome==='applied'){previews.delete(request.params.token);await release(preview.lease);await retire(preview.record);}
  }catch{
   const record=active.record??preview?.record;
   if(record)unknownOwners.add(key(record.binding.target));
   return{...response,result:{...receipt,outcome:'unknown',error:{code:'unknown',message:'Native Code file cleanup is unconfirmed; do not replay.'}}};
  }
  return response;
 }
 function closePlatform(){return platformClosePromise??=(async()=>{
  closing=true;await Promise.allSettled([...pending]);
  for(const lease of [...leases])await release(lease);
  for(const record of registrations.values()){record.live=false;await transfer.revoke(record.transfer);}
  registrations.clear();assets.clear();previews.clear();projectGrants.clear();closed=true;
  return{confirmed:true};
 })();}
 return Object.freeze({
  async registerProjectDirectory(binding){
   for(const [id,grant] of projectGrants)if(now()>=grant.expiresAt)projectGrants.delete(id);
   const keys=['target','selection','path','volume','index'];
   if(!binding||Object.keys(binding).length!==keys.length||keys.some(k=>!Object.hasOwn(binding,k))||typeof binding.path!=='string'||!path.isAbsolute(binding.path)||typeof binding.selection!=='string'||binding.selection.length>4096||!/^\d+$/.test(binding.volume)||!/^\d+$/.test(binding.index)||projectGrants.size>=8)fail('Invalid owned project selection.','denied');
   if(!sameOptional(controller.readCodeSelection().target,binding.target)||controller.readCodeSelection().selection!==binding.selection)fail('Project selection changed.');
   const grant={...structuredClone(binding),expiresAt:now()+30000};await verifyProject(grant);
   const capability=randomUUID();projectGrants.set(capability,grant);return capability;
  },
  register(binding,isCurrent){
   const keys=['generation','ownerId','windowId','viewId','documentEpoch','target','selection','draftRevision','actionId'];
   if(!binding||Object.keys(binding).length!==keys.length||Object.keys(binding).some(k=>!keys.includes(k))||binding.generation!==generation||!/^native-code-[1-9][0-9]*$/.test(binding.ownerId)||!id(binding.windowId)||!id(binding.viewId)||!Number.isSafeInteger(binding.documentEpoch)||binding.documentEpoch<0||!id(binding.actionId)||typeof binding.selection!=='string'||binding.selection.length>4096||typeof binding.draftRevision!=='string'||binding.draftRevision.length>20||! /^(0|[1-9][0-9]*)$/.test(binding.draftRevision)||BigInt(binding.draftRevision)>18446744073709551615n||!binding.target||Object.keys(binding.target).length!==2||!id(binding.target.projectId)||binding.target.taskId!==null&&!id(binding.target.taskId)||typeof isCurrent!=='function'||registrations.size>=32||actions.size>=4096||actions.has(binding.actionId))fail('Invalid native Code registrar binding.','denied');
   const record={binding:structuredClone(binding),current:isCurrent,live:true};requireCurrent(record);
   record.transfer=transfer.registerCode({generation,ownerId:binding.ownerId,windowId:binding.windowId,documentEpoch:binding.documentEpoch,sourceRevision:binding.draftRevision,itemId:binding.target.taskId},()=>current(record));
   const cap=Object.freeze({});registrations.set(cap,record);actions.add(binding.actionId);return cap;
  },
  transferAuthority(cap){return registration(cap).transfer;},
  bindGrant(cap,grant,purpose){
   const record=registration(cap);if(!purposes.has(purpose)||!id(grant)||assets.size>=32)fail('Invalid native Code file purpose.','denied');
   const capability=randomUUID();assets.set(capability,{record,grant,purpose});return capability;
  },
  async revoke(cap){if(retired.has(cap))return{revoked:true,cleanup:'confirmed'};const record=registrations.get(cap);if(!record)fail('Unknown native Code owner.','denied');record.live=false;await Promise.allSettled([...pending]);if(unknownOwners.has(key(record.binding.target)))return{revoked:true,cleanup:'unknown'};await transfer.revoke(record.transfer);for(const [id,asset]of assets)if(asset.record===record)assets.delete(id);registrations.delete(cap);retired.add(cap);return{revoked:true,cleanup:'confirmed'};},
  request(request){if(request?.method==='shutdown'){try{validateCodeRequest(request,generation);}catch{return adapter.request(request);}return this.close().then(result=>({protocol:2,generation,kind:'response',requestId:request.requestId,method:request.method,result}));}const p=execute(request);pending.add(p);p.then(()=>pending.delete(p),()=>pending.delete(p));return p;},
  subscribe:listener=>adapter.subscribe(listener),checkAckDeadline:()=>adapter.checkAckDeadline(),
  closePlatform,
  close(){return closePromise??=(async()=>{let result;try{await closePlatform();}finally{result=await adapter.close();}return result;})();},
 });
}
