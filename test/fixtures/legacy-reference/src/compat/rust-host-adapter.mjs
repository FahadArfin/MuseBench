import {createHash,createHmac,randomBytes,randomUUID,timingSafeEqual} from 'node:crypto';
import {HostError,reject,revision,identifier,utf8Prefix,METHODS,MAX_FRAME_BYTES} from '../shared/native-host-protocol.mjs';

const hash=value=>createHash('sha256').update(typeof value==='string'?value:JSON.stringify(value)).digest('hex');
const bytes=value=>Buffer.byteLength(JSON.stringify(value));
const draftPayload=d=>({text:d?.text??'',mode:d?.mode??'chat',files:d?.files??[],images:d?.images??[],annotations:d?.annotations??[]});
const summary=(value,max=200)=>utf8Prefix(typeof value==='string'?value:'',max);
export function createRustHostAdapter({controller,generation,initialRevision='0',now=Date.now}){
 identifier(generation,'generation');let current=revision(initialRevision),reservedRevisions=0n,acknowledged=0n,lastReadRevision=null,inFlight=null,pending=null,closed=false,closing=null;
 const secret=randomBytes(32),listeners=new Set(),drafts=new Map(),lanes=new Map();
 const token=value=>{const body=Buffer.from(JSON.stringify({generation,...value})).toString('base64url');return body+'.'+createHmac('sha256',secret).update(body).digest('base64url');};
 const untoken=(value,type)=>{try{if(typeof value!=='string'||value.length>4096)throw Error();const [body,signature,...extra]=value.split('.'),expected=createHmac('sha256',secret).update(body).digest();if(extra.length||!signature||!timingSafeEqual(Buffer.from(signature,'base64url'),expected))throw Error();const result=JSON.parse(Buffer.from(body,'base64url'));if(result.generation!==generation||result.type!==type)throw Error();return result;}catch{throw new HostError('stale','Cursor or body reference expired; reread history.');}};
 const emit=value=>{inFlight={...value,sentAt:now()};for(const listener of listeners)try{listener(value);}catch{listeners.delete(listener);}};
 const requireRevisionCapacity=()=>{if(current+reservedRevisions>=18446744073709551615n)throw reject('State revision exhausted; new launch required.');};
 const invalidate=(changedTaskIds=[],reserved=false)=>{
  if(closed)return;if(reserved)reservedRevisions--;else requireRevisionCapacity();current++;
  const event={revision:String(current),changedTaskIds:changedTaskIds.slice(0,100),resync:changedTaskIds.length>100};
  if(inFlight){const changed=[...new Set([...(pending?.changedTaskIds??[]),...event.changedTaskIds])];pending={...event,changedTaskIds:changed.slice(0,100),resync:event.resync||pending?.resync===true||changed.length>100};}else emit(event);
 };
 const off=controller.subscribe(state=>invalidate((state?.tasks??[]).slice(0,101).map(t=>t.id)));
 function owner(input,state=controller.getState()){
  const projectId=identifier(input.projectId,'project ID'),taskId=input.taskId==null?null:identifier(input.taskId,'task ID');
  if(!state.projects.some(p=>p.id===projectId)||taskId!==null&&!state.tasks.some(t=>t.id===taskId&&t.projectId===projectId))throw reject('Draft owner is unavailable.');return{projectId,taskId,key:projectId+':'+(taskId??'new'),state};
 }
 function draftIdentity(o){const payload=draftPayload(o.state.drafts?.[o.key]),fingerprint=hash(payload);let entry=drafts.get(o.key);if(!entry||entry.fingerprint!==fingerprint){entry={fingerprint,draftRevision:randomUUID()};drafts.set(o.key,entry);}return{...payload,projectId:o.projectId,taskId:o.taskId,draftRevision:entry.draftRevision};}
 function snapshotRead(){
  const state=controller.getState();if(state.projects.length>1000||state.tasks.length>1000)throw reject('Snapshot collection limit exceeded.');
  const projects=state.projects.map(p=>({id:identifier(p.id),name:summary(p.name)}));
  const tasks=state.tasks.map(t=>({id:identifier(t.id),projectId:identifier(t.projectId),title:summary(t.title),status:summary(t.status,64)}));
  const owners=[...projects.map(p=>({projectId:p.id,taskId:null})),...tasks.map(t=>({projectId:t.projectId,taskId:t.id}))];
  const projected=owners.map(o=>{const d=draftIdentity(owner(o,state));if(typeof d.text!=='string'||d.text.length>16000)throw reject('Draft exceeds snapshot limit.');return{projectId:d.projectId,taskId:d.taskId,text:d.text,mode:d.mode,draftRevision:d.draftRevision,hasAttachments:Boolean(d.files.length||d.images.length||d.annotations.length)};});
  const result={revision:String(current),projects,tasks,activeProjectId:state.activeProject?.id??null,activeTaskId:state.task?.id??null,drafts:projected};if(bytes(result)>MAX_FRAME_BYTES-2048)throw reject('Snapshot frame budget exceeded.');lastReadRevision=current;return result;
 }
 function fullMessage(taskId,messageId){
  identifier(taskId,'task ID');identifier(messageId,'message ID');let offset=0,body='',record,coverage;
  do{const page=controller.readChatHistory({taskId,messageId,offset,limit:1});const part=page.messages[0];if(!part)throw new HostError('stale','Message no longer available; reread history.');if(!Number.isInteger(part.textLength)||part.textLength>1048576||part.textLength<0||typeof part.text!=='string'||part.text.length>12000)throw reject('Invalid controller history bounds.');
   if(record&&record.textLength!==part.textLength)throw new HostError('stale','Message changed during read; reread history.');record=part;coverage=page.coverage;body+=part.text;offset+=part.text.length;if(!part.text.length&&offset<part.textLength)throw reject('Incomplete controller history.');
  }while(offset<record.textLength);
  return{record,body,coverage,recordRevision:hash({body,role:record.role,at:record.at,turnId:record.turnId,captureTruncated:record.captureTruncated})};
 }
 function displayMessage(taskId,{record,textPreview,previewIncomplete,recordRevision}){
  return{id:identifier(record.id),role:record.role,at:summary(record.at,100),...(record.turnId?{turnId:identifier(record.turnId)}:{}),
   textPreview,previewIncomplete,captureTruncated:record.captureTruncated===true,bodyRef:token({type:'body',taskId,messageId:record.id,recordRevision}),
   attachments:(record.images??[]).slice(0,20).map(i=>({id:summary(i.id),name:summary(i.name),mime:summary(i.mime,100)}))};
 }
 function originalMessage(taskId,item){
  const {record,body,recordRevision}=fullMessage(taskId,item.id),textPreview=utf8Prefix(body,8192);
  return {record,recordRevision,textPreview,previewIncomplete:textPreview.length<body.length};
 }
 function finishHistoryPage(taskId,items,source,materialize){
  const result={messages:[],nextCursor:null,coverage:source.coverage,total:source.total};let oldest=null,omitted=false;
  for(const item of items.toReversed()){
   const message=displayMessage(taskId,materialize(item));
   result.messages.unshift(message);if(bytes(result)>512*1024-4096){result.messages.shift();omitted=true;break;}oldest=message.id;
  }
  if((omitted||source.more)&&oldest)result.nextCursor=token({type:'history',taskId,before:oldest});
  return result;
 }
 // Sign the same body and continuation references for either database reader.
 async function nativeHistoryPage({taskId,cursor,pageSize=50},anchor,read){
  identifier(taskId,'task ID');
  if(!Number.isInteger(pageSize)||pageSize<1||pageSize>100)throw reject('Invalid history page size.');
  let before=null;
  if(cursor){const c=untoken(cursor,'history');if(c.taskId!==taskId)throw new HostError('stale','History cursor belongs to another task.');before=c.before;}
  const page=await read({before,anchor:anchor??null});
  if(!page)return null;
  if(!anchor)return finishHistoryPage(taskId,page.messages,page,item=>item);
  const result={messages:page.messages.map(item=>displayMessage(taskId,item)),nextCursor:null,coverage:page.coverage,total:page.total};
  if(bytes(result)>512*1024-4096)throw reject('History context exceeds its bounded response.');
  return result;
 }
 // Source-private reader: the caller must bind the anchor to its issued find result.
 function historyContext({taskId,messageId}={}){
  identifier(taskId,'task ID');identifier(messageId,'message ID');
  const anchor=controller.readChatHistory({taskId,messageId,limit:1});
  if(anchor.messages.length!==1||anchor.messages[0].id!==messageId)throw new HostError('stale','Matched message no longer available.');
  const previous=controller.readChatHistory({taskId,before:messageId,limit:7});
  const following=controller.readChatHistory({taskId,after:messageId,limit:7});
  if(previous.total!==anchor.total||following.total!==anchor.total||previous.coverage!==anchor.coverage||following.coverage!==anchor.coverage)throw new HostError('stale','History changed while reading context.');
  const messages=[...previous.messages,...anchor.messages,...following.messages].map(item=>displayMessage(taskId,originalMessage(taskId,item)));
  const result={messages,nextCursor:null,coverage:anchor.coverage,total:anchor.total};
  if(bytes(result)>512*1024-4096)throw reject('History context exceeds its bounded response.');
  return result;
 }
 function historyRead({taskId,cursor,pageSize=50}={}){
  identifier(taskId,'task ID');if(!Number.isInteger(pageSize)||pageSize<1||pageSize>100)throw reject('History page size must be 1..100.');
  let before;if(cursor){const c=untoken(cursor,'history');if(c.taskId!==taskId)throw new HostError('stale','History cursor belongs to another task.');before=c.before;}
  const selected=[];let lastPage,remaining=pageSize;
  while(remaining>0){lastPage=controller.readChatHistory({taskId,...(before?{before}:{}),limit:Math.min(50,remaining)});selected.unshift(...lastPage.messages);remaining-=lastPage.messages.length;if(!lastPage.before||!lastPage.messages.length)break;before=lastPage.before;}
  return finishHistoryPage(taskId,selected,{coverage:lastPage?.coverage??'app-received',total:lastPage?.total??0,more:!!lastPage?.before},item=>originalMessage(taskId,item));
 }
 function textOffset(bodyRef,cursor){
  if(!cursor)return 0;
  const c=untoken(cursor,'text');if(c.bodyRef!==bodyRef||!Number.isInteger(c.offset)||c.offset<0)throw new HostError('stale','Invalid text cursor.');
  return c.offset;
 }
 async function nativeMessageTextRead({bodyRef,cursor},taskId,read){
  const ref=untoken(bodyRef,'body');
  if(ref.taskId!==taskId)throw new HostError('stale','Body owner changed.');
  const part=await read({messageId:ref.messageId,recordRevision:ref.recordRevision,offset:textOffset(bodyRef,cursor)});
  if(!part)return null;
  if(part.recordRevision!==ref.recordRevision)throw new HostError('stale','Message revision changed; reread history.');
  return{text:part.text,recordRevision:part.recordRevision,captureTruncated:part.captureTruncated,coverage:part.coverage,
   nextCursor:part.nextOffset===null?null:token({type:'text',bodyRef,offset:part.nextOffset})};
 }
 function messageTextRead({bodyRef,cursor}={}){
  const ref=untoken(bodyRef,'body'),message=fullMessage(ref.taskId,ref.messageId);if(ref.recordRevision!==message.recordRevision)throw new HostError('stale','Message revision changed; reread history.');const offset=textOffset(bodyRef,cursor);
  if(offset>message.body.length)throw new HostError('stale','Invalid text cursor.');
  const text=utf8Prefix(message.body.slice(offset),65536),next=offset+text.length;
  return{text,recordRevision:message.recordRevision,nextCursor:next<message.body.length?token({type:'text',bodyRef,offset:next}):null,captureTruncated:message.record.captureTruncated===true,coverage:message.coverage};
 }
 function draftSave(input){
  if(closed||closing)return Promise.reject(reject('Host is closing.'));let binding;try{binding=owner(input);if(typeof input.text!=='string'||input.text.length>16000||typeof input.expectedDraftRevision!=='string')throw reject('Invalid draft save.');}catch(error){return Promise.reject(error);}
  const previous=lanes.get(binding.key)??Promise.resolve();const operation=previous.catch(()=>{}).then(async()=>{
   const o=owner(input),before=draftIdentity(o);if(before.draftRevision!==input.expectedDraftRevision)throw new HostError('conflict','Draft changed; reread snapshot before saving.');
   // Reserve before dispatch across every owner lane; notifications cannot consume a
   // pending save's final u64 slot while persistence is awaiting its controller queue.
   requireRevisionCapacity();reservedRevisions++;
   try{await controller.saveCodeDraft({projectId:o.projectId,taskId:o.taskId,text:input.text,files:before.files,images:before.images,annotations:before.annotations,mode:before.mode});}catch{reservedRevisions--;throw reject('Draft persistence failed.');}
   const saved=draftPayload(controller.getState().drafts?.[o.key]),draftRevision=randomUUID();drafts.set(o.key,{fingerprint:hash(saved),draftRevision});invalidate(o.taskId?[o.taskId]:[],true);return{projectId:o.projectId,taskId:o.taskId,durable:true,draftRevision};
  });lanes.set(binding.key,operation);void operation.finally(()=>{if(lanes.get(binding.key)===operation)lanes.delete(binding.key);}).catch(()=>{});return operation;
 }
 function stateAck({revision:value}={}){const applied=revision(value);if(applied<=acknowledged)return{acknowledgedRevision:String(acknowledged)};const sent=inFlight?revision(inFlight.revision):null;
  if(applied!==sent&&(applied!==lastReadRevision||sent!==null&&applied<sent))throw reject('Ack does not match a sent invalidation or current snapshot.');
  acknowledged=applied;inFlight=null;if(pending){const latest=pending;pending=null;if(revision(latest.revision)>applied)emit(latest);}return{acknowledgedRevision:String(acknowledged)};}
 function checkAckDeadline(){if(inFlight&&now()-inFlight.sentAt>=2000){const latest=pending??inFlight;pending=null;emit({revision:latest.revision,changedTaskIds:latest.changedTaskIds,resync:true});}}
 function close(){if(closing)return closing;closing=(async()=>{await Promise.allSettled([...lanes.values()]);closed=true;off();listeners.clear();await controller.close();return{persistenceDrained:true,termination:'owner-must-confirm'};})();return closing;}
 function hello({capabilities=[]}={}){if(!Array.isArray(capabilities)||capabilities.length>3||capabilities.some(c=>!['fixture','history','drafts'].includes(c)))throw reject('Requested capability is unavailable.');return{protocol:1,generation,methods:METHODS,capabilities:{fixture:true,history:true,drafts:true,realProviders:false}};}
 return Object.freeze({hello,snapshotRead,historyRead,historyContext,nativeHistoryPage,messageTextRead,nativeMessageTextRead,draftSave,stateAck,checkAckDeadline,subscribe(fn){listeners.add(fn);return()=>listeners.delete(fn);},close});
}
