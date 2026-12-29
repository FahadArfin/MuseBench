import {isDeepStrictEqual} from 'node:util';
import {currencyDigits,formatMoney} from '../shared/finance-model.mjs';
import {ordinaryFinanceExample} from './ordinary-finance-example.mjs';
import {validatePersonalEnvelope} from './personal-host-endpoint.mjs';
import {createFinanceKeyTransport} from './finance-protection.mjs';
import {createSpacesKeyTransport} from './spaces-protection.mjs';
import {transferOrdinaryImport,validOrdinaryPreview} from './ordinary-finance-import.mjs';
import {validColdState,validColdActivity,nativeFinanceOrder} from './ordinary-finance-state.mjs';
import {ordinaryFinanceCsvPreview,ordinaryFinanceColumnFields,formatOrdinaryMoney} from './ordinary-finance-csv.mjs';
// Post-authentication ordinary Code framing over an already-owned duplex channel.
// This module supplies no profile/package/process authority or verifier.
import {FrameDecoder,encodeFrame,encodeSensitiveFrame,MAX_IN_FLIGHT,MAX_QUEUE_BYTES} from '../shared/native-host-protocol.mjs';
import {createOrdinarySpeech} from './native-ordinary-speech.mjs';
import {validateOrdinaryCodeRequest} from '../shared/native-ordinary-code-protocol.mjs';

/** The caller retains the original source and authenticated channel. A transport
 * failure fences publication and closes that same source; it never retries an
 * admitted request or reports source cleanup as OS process cleanup. */
export function attachOrdinaryCodeChannel({source,generation,input,output,onDisconnect,speechOptions=null}) {
 if(!source?.ordinaryEndpoint||typeof source.ordinaryEndpoint.request!=='function'||typeof source.ordinaryEndpoint.subscribe!=='function'||typeof source.closeSource!=='function'||typeof generation!=='string'||!input?.on||!output?.write||typeof onDisconnect!=='function')throw Error('Retained source and owned channel required.');
 const endpoint=source.ordinaryEndpoint,decoder=new FrameDecoder({wipeBodies:true}),pending=new Set(),writes=[],seen=new Set(),drainWaiters=[];
 let bytes=0,writing=false,closing=false,failed=false,negotiated=false,negotiating=false,earlyEvent=null,closePromise=null,speechPending=0,activeRename=null,activeCreate=null,publication=null,activeCheckpoint=null,preparedCheckpoint=null,checkpointPublication=null,officeReader=null,activeFinance=null,financePublication=null,activeSites=null,sitesPublication=null,activeSpaces=null,spacesPublication=null,personal=null,personalNamespace=null,personalRetired=false,personalReverse=0,personalReverseBytes=0;
 const speech=speechOptions?createOrdinarySpeech({...speechOptions,generation,send}):null;
 function cancelCheckpoint(){if(checkpointPublication){const pending=checkpointPublication;checkpointPublication=null;pending.reject(Error('Checkpoint publication interrupted.'));}}
 function cancelPublication(){if(publication){const pending=publication;publication=null;pending.reject(Error('Work publication interrupted.'));}}
 let financeRead=null;
 function cancelFinance(){if(financePublication){const pending=financePublication;financePublication=null;pending.reject(Error('Finance publication interrupted.'));}if(financeRead){const pending=financeRead;financeRead=null;pending.reject(Error('Finance read interrupted.'));}financeKeys.close();}
 function cancelSites(){if(sitesPublication){const p=sitesPublication;sitesPublication=null;p.reject(Error('Sites publication interrupted.'));}}
 function cancelSpaces(){if(spacesPublication){const p=spacesPublication;spacesPublication=null;p.reject(Error('Spaces publication interrupted.'));}spacesKeys.close();}
 function fail(){if(failed)return;cancelHistoryReads();personal?.disconnect();cancelCheckpoint();cancelPublication();cancelFinance();cancelSites();cancelSpaces();failed=true;closing=true;speech?.abort();input.pause?.();decoder.dispose();while(drainWaiters.length)drainWaiters.shift()();input.destroy?.();void close().catch(()=>{});try{onDisconnect();}catch{}}
 function flush(){if(writing||failed)return;if(!writes.length){while(drainWaiters.length)drainWaiters.shift()();return;}writing=true;const frame=writes.shift();try{output.write(frame,error=>{bytes-=frame.length;frame.fill(0);writing=false;if(error)fail();else flush();});}catch{bytes-=frame.length;frame.fill(0);writing=false;fail();}}
 const drained=()=>!writing&&!writes.length?Promise.resolve():new Promise(resolve=>drainWaiters.push(resolve));
 function send(value,secret=false){if(failed)throw Error('Ordinary channel closed.');const frame=secret?encodeSensitiveFrame(value):encodeFrame(value);if(bytes+frame.length>MAX_QUEUE_BYTES){frame.fill(0);fail();throw Error('Ordinary channel output capacity.');}bytes+=frame.length;writes.push(frame);flush();}
 const off=endpoint.subscribe(event=>{if(closing||failed)return;if(!negotiated){earlyEvent=event;return;}try{send(event);}catch{fail();}});
 async function close(){return closePromise??=(async()=>{closing=true;cancelHistoryReads();cancelCheckpoint();cancelPublication();cancelFinance();cancelSites();cancelSpaces();off();let speechError;try{await speech?.close();}catch(e){speechError=e;}input.pause?.();await Promise.allSettled([...pending]);for(const frame of writes)frame.fill(0);writes.length=0;decoder.dispose();try{await officeReader?.close();}finally{officeReader=null;}await source.closeSource();if(speechError)throw speechError;})();}
 function publishWorkFile(params){
  const owner=activeCreate??activeRename,maximum=activeCreate?4:5;
  if(closing||failed||!owner||publication||owner.sequence>=maximum)throw Error('Work publication unavailable.');
  const sequence=++owner.sequence,requestId=owner.requestId;
  return new Promise((resolve,reject)=>{publication={requestId,sequence,resolve,reject};try{send({protocol:1,kind:'ordinary-work-publication',generation,requestId,sequence,params});}catch(error){publication=null;reject(error);}});
 }
 function stageWorkParagraph(params){
  const owner=activeRename;
  if(closing||failed||!owner?.edit||owner.sequence!==0||owner.staged||publication)throw Error('Selected paragraph staging unavailable.');
  owner.staged=true;
  return new Promise((resolve,reject)=>{publication={requestId:owner.requestId,paragraph:true,resolve,reject};try{send({protocol:1,kind:'ordinary-work-paragraph-stage',generation,requestId:owner.requestId,params});}catch(error){publication=null;reject(error);}});
 }
 async function publishCheckpoint(payload){
  if(!activeCheckpoint||checkpointPublication||!Buffer.isBuffer(payload.bytes)||payload.bytes.length>16*1024*1024)throw Error('Checkpoint publication unavailable.');
  const owner=activeCheckpoint,sendPart=async params=>{const sequence=++owner.sequence;await new Promise((resolve,reject)=>{checkpointPublication={requestId:owner.requestId,sequence,resolve,reject};try{send({protocol:1,kind:'ordinary-checkpoint-publication',generation,requestId:owner.requestId,sequence,params},true);}catch(e){checkpointPublication=null;reject(e);}});};
  await sendPart({phase:'begin',path:payload.path,beforeHash:payload.beforeHash,afterHash:payload.afterHash,operationId:payload.operationId,byteLength:payload.bytes.length});
  for(let offset=0;offset<payload.bytes.length;offset+=32768)await sendPart({phase:'chunk',offset,data:payload.bytes.subarray(offset,offset+32768).toString('base64')});
  await sendPart({phase:'commit'});return true;
 }
 const financeKeys=createFinanceKeyTransport({generation,send:value=>{send(value,true);return !failed;},onFatal:fail,budget:{tryAcquire(size,parent){if(closing||failed||!activeFinance||activeFinance.id!==parent||activeFinance.keyBusy||size>8192)return false;activeFinance.keyBusy=true;return true;},release(_size,parent){if(activeFinance?.id===parent)activeFinance.keyBusy=false;}}});
 function publishFinance(params){
  if(closing||failed||!activeFinance||activeFinance.operation!=='commit'||activeFinance.nativeImport||financePublication||!params||Object.keys(params).sort().join(',')!=='bytes,destinationLeaf,expectedSha256,phase,sha256,tempLeaf'||params.phase!=='finance'||params.destinationLeaf!=='finance.bin'||!/^\.finance-[a-f0-9-]{36}\.tmp$/.test(params.tempLeaf??'')||!Number.isSafeInteger(params.bytes)||params.bytes<1||params.bytes>40*1024*1024||!/^[a-f0-9]{64}$/.test(params.sha256??'')||params.expectedSha256!==null&&!/^[a-f0-9]{64}$/.test(params.expectedSha256))throw Error('Finance publication unavailable.');
  const requestId=activeFinance.id;return new Promise((resolve,reject)=>{financePublication={requestId,resolve,reject};try{send({protocol:1,kind:'ordinary-finance-publication',generation,requestId,params});}catch(error){financePublication=null;reject(error);}});
 }
 function publishSites(params){
  if(closing||failed||!activeSites||!['create','save','saveVersion','updateMetadata'].includes(activeSites.operation)||sitesPublication||activeSites.sequence>=2||!params||Object.keys(params).sort().join(',')!=='bytes,destinationLeaf,expectedSha256,phase,sha256,tempLeaf'||params.phase!==( ['saveVersion','updateMetadata'].includes(activeSites.operation)?'library':activeSites.sequence===0?'bundle':'library')||['saveVersion','updateMetadata'].includes(activeSites.operation)&&activeSites.sequence!==0||!/^\.sites-[a-f0-9-]{36}\.tmp$/.test(params.tempLeaf??'')||!Number.isSafeInteger(params.bytes)||params.bytes<1||params.bytes>38*1024*1024||!/^[a-f0-9]{64}$/.test(params.sha256??'')||params.expectedSha256!==null&&!/^[a-f0-9]{64}$/.test(params.expectedSha256)||!(params.phase==='library'?params.destinationLeaf==='library.json':/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}-[a-f0-9]{64}\.json$/.test(params.destinationLeaf??'')))throw Error('Sites publication unavailable.');
  const sequence=++activeSites.sequence,requestId=activeSites.id;return new Promise((resolve,reject)=>{sitesPublication={requestId,sequence,resolve,reject};try{send({protocol:1,kind:'ordinary-sites-publication',generation,requestId,sequence,params});}catch(error){sitesPublication=null;reject(error);}});
 }
 const spacesKeys=createSpacesKeyTransport({generation,send:value=>{send(value,true);return !failed;},onFatal:fail,budget:{tryAcquire(size,parent){if(closing||failed||!activeSpaces||activeSpaces.id!==parent||activeSpaces.keyBusy||size>8192)return false;activeSpaces.keyBusy=true;return true;},release(_size,parent){if(activeSpaces?.id===parent)activeSpaces.keyBusy=false;}}});
 function publishSpaces(params){
  if(closing||failed||!activeSpaces||!['create','select'].includes(activeSpaces.operation)||spacesPublication||activeSpaces.sequence>=3||!params||Object.keys(params).sort().join(',')!=='bytes,destinationLeaf,expectedSha256,phase,sha256,tempLeaf'||!(params.phase==='port'&&activeSpaces.operation==='create'&&activeSpaces.sequence===0&&params.destinationLeaf==='hub.json'&&/^\.hub-[a-f0-9-]{36}\.tmp$/.test(params.tempLeaf??'')&&params.expectedSha256===null||params.phase==='connections'&&params.destinationLeaf==='connections.bin'&&/^\.connections-[a-f0-9-]{36}\.tmp$/.test(params.tempLeaf??''))||!Number.isSafeInteger(params.bytes)||params.bytes<1||params.bytes>2*1024*1024||!/^[a-f0-9]{64}$/.test(params.sha256??'')||params.expectedSha256!==null&&!/^[a-f0-9]{64}$/.test(params.expectedSha256))throw Error('Spaces publication unavailable.');
  const sequence=++activeSpaces.sequence,requestId=activeSpaces.id;return new Promise((resolve,reject)=>{spacesPublication={requestId,sequence,resolve,reject};try{send({protocol:1,kind:'ordinary-spaces-publication',generation,requestId,sequence,params});}catch(error){spacesPublication=null;reject(error);}});
 }
 const openWorkReader=()=>source.openWorkReader({publishWorkFile});
 const historyReads=new Map();
 function cancelHistoryReads(){
  for(const pending of historyReads.values())pending.reject(Error('History reader closed.'));
  historyReads.clear();
 }
 function historyReader(id,kind='ordinary-history-find'){
  let used=false;
  return (params,onEvent)=>{
   if(used||closing||failed||onEvent&&!['ordinary-exec-plan','ordinary-exec-chat'].includes(kind))throw Error('Native reader expired.');
   used=true;
   return new Promise((resolve,reject)=>{
    historyReads.set(id,{resolve,reject,kind,onEvent});
    try{send({protocol:1,kind:kind+'-read',generation,requestId:id,...(params?{params}:{})});}
    catch(error){historyReads.delete(id);reject(error);}
   });
  };
 }
 function receive(request,nativeHistory=false){
  if(request?.kind==='ordinary-code-snapshot'||request?.kind==='ordinary-history-find'||request?.kind==='ordinary-task-page'||request?.kind==='ordinary-message-body'||request?.kind==='ordinary-chat-search'||request?.kind==='ordinary-draft-shelf'||request?.kind==='ordinary-discovery-packages'||request?.kind==='ordinary-draft-plan'||request?.kind==='ordinary-model-catalog'||request?.kind==='ordinary-exec-connect'||request?.kind==='ordinary-exec-disconnect'||request?.kind==='ordinary-exec-plan'||request?.kind==='ordinary-exec-queued-plan'||request?.kind==='ordinary-exec-chat'){
   const method={'ordinary-code-snapshot':'code.snapshot','ordinary-task-page':'history.read','ordinary-history-find':'code.history.find','ordinary-message-body':'messageText.read','ordinary-chat-search':'code.chats.search','ordinary-draft-shelf':'code.prompts.read','ordinary-discovery-packages':'code.discovery.inspect','ordinary-draft-plan':'code.draft.save','ordinary-model-catalog':'code.runtime.models','ordinary-exec-connect':'code.runtime.connect','ordinary-exec-disconnect':'code.runtime.disconnect','ordinary-exec-plan':'code.message.send','ordinary-exec-queued-plan':'code.queue.send','ordinary-exec-chat':'code.message.send'}[request.kind];
   if(!negotiated||closing||nativeHistory||Object.keys(request).sort().join(',')!=='kind,request'||request.request?.method!==method||request.request.kind!=='request'||request.kind==='ordinary-draft-plan'&&request.request.params?.textOnly!==true||request.kind==='ordinary-exec-plan'&&request.request.params?.mode!=='plan'||request.kind==='ordinary-exec-chat'&&request.request.params?.mode!=='chat')throw Error('Invalid native history request.');
   return receive(request.request,request.kind==='ordinary-exec-queued-plan'?'ordinary-exec-plan':request.kind);
  }
  if(request?.kind==='ordinary-exec-plan-event'||request?.kind==='ordinary-exec-chat-event'){
   const active=historyReads.get(request.requestId);
   if(closing||failed||(!active||request.kind!==active.kind+'-event')||typeof active.onEvent!=='function'||request.protocol!==1||
      request.generation!==generation||Object.keys(request).sort().join(',')!=='event,generation,kind,protocol,requestId')throw Error('Invalid native Plan observation.');
   active.onEvent(request.event);return;
  }
  if(request?.kind==='ordinary-code-snapshot-result'||request?.kind==='ordinary-history-find-result'||request?.kind==='ordinary-imported-page-result'||request?.kind==='ordinary-task-page-result'||request?.kind==='ordinary-message-body-result'||request?.kind==='ordinary-chat-search-result'||request?.kind==='ordinary-draft-shelf-result'||request?.kind==='ordinary-discovery-packages-result'||request?.kind==='ordinary-draft-plan-result'||request?.kind==='ordinary-model-catalog-result'||request?.kind==='ordinary-exec-connect-result'||request?.kind==='ordinary-exec-disconnect-result'||request?.kind==='ordinary-exec-plan-result'||request?.kind==='ordinary-exec-chat-result'){
   const pending=historyReads.get(request.requestId);
   if(!pending||request.kind!==pending.kind+'-result'||closing||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,protocol,requestId,result')throw Error('Invalid native history result.');
   historyReads.delete(request.requestId);
   if(request.result==='stale')pending.reject(Object.assign(Error('History owner changed.'),{code:'stale'}));
   else pending.resolve(request.result);
   return;
  }
  if(request?.kind==='ordinary-checkpoint-publication-result'){
   const p=checkpointPublication;if(!p||request.protocol!==1||request.generation!==generation||request.requestId!==p.requestId||request.sequence!==p.sequence||typeof request.applied!=='boolean'||Object.keys(request).sort().join(',')!=='applied,generation,kind,protocol,requestId,sequence')throw Error('Invalid checkpoint publication receipt.');checkpointPublication=null;if(request.applied)p.resolve();else p.reject(Error('Checkpoint publication was not confirmed.'));return;
  }
  if(request?.kind==='ordinary-checkpoint-restore'){
   if(closing||!negotiated||activeCheckpoint||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid checkpoint restore request.');
   seen.add(request.requestId);activeCheckpoint={requestId:request.requestId,sequence:0};const base={protocol:1,kind:'ordinary-checkpoint-restore-response',generation,requestId:request.requestId};
   const op=endpoint.checkpointRestore(request.requestId,request.params,publishCheckpoint).then(result=>{if(!failed)send({...base,result});},()=>{if(!failed)send({...base,error:{code:'unknown'}});}).catch(()=>fail());pending.add(op);void op.finally(()=>{cancelCheckpoint();activeCheckpoint=null;pending.delete(op);}).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-project-directory'||request?.kind==='ordinary-checkpoint-directory'){
   const restore=request.kind==='ordinary-checkpoint-directory'?request.restoreRequest:null;
   if(request.kind==='ordinary-checkpoint-directory'){
    validateOrdinaryCodeRequest(restore,generation,'ordinary-code-v1');
    if(restore.method!=='code.checkpoint.restore'||activeCheckpoint||seen.has(restore.requestId)||restore.requestId===request.requestId||!isDeepStrictEqual(restore.params.target,request.params?.target)||restore.params.expected.selection!==request.params?.selection)throw Error('Invalid checkpoint directory binding.');
    preparedCheckpoint=null;
   }
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!==(restore?'generation,kind,params,protocol,requestId,restoreRequest':'generation,kind,params,protocol,requestId')||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid native directory grant request.');
   seen.add(request.requestId);const base={protocol:1,kind:restore?'ordinary-checkpoint-directory-response':'ordinary-project-directory-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(()=>endpoint.projectDirectory(request.requestId,request.params)).then(result=>{if(!closing&&!failed){if(restore)preparedCheckpoint={request:restore,capability:result.capability};send({...base,result});}},()=>{if(!closing&&!failed)send({...base,error:{code:'unavailable'}});}).catch(()=>fail());
   pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-conversation-import'||request?.kind==='ordinary-chat-transcript'){
   const exporting=request.kind==='ordinary-chat-transcript';
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid conversation import request.');
   seen.add(request.requestId);const base={protocol:1,kind:exporting?'ordinary-chat-transcript-response':'ordinary-conversation-import-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(()=>exporting?endpoint.readTranscript(request.params):endpoint.conversationImport(request.requestId,request.params)).then(result=>{if(!closing&&!failed)send({...base,result},true);},error=>{if(!closing&&!failed)send({...base,error:{code:error?.code==='unknown'?'unknown':'unavailable'}});}).catch(()=>fail());
   pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-draft-image-upload'){
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid draft image upload request.');
   seen.add(request.requestId);
   const op=Promise.resolve().then(()=>endpoint.draftImageUpload(request.requestId,request.params)).then(response=>{
    if(!closing&&!failed)send(response);
   }).catch(()=>fail());
   pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-draft-files-list'||request?.kind==='ordinary-draft-file-attach'){
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid context file request.');
   seen.add(request.requestId);
   const route=request.kind==='ordinary-draft-files-list'?endpoint.browseDraftFiles:endpoint.attachDraftFile;
   const op=Promise.resolve().then(()=>route(request.requestId,request.params)).then(response=>{
    if(!closing&&!failed)send(response);
   }).catch(()=>fail());
   pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-draft-attachment-remove'){
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid draft attachment removal request.');
   seen.add(request.requestId);
   const op=Promise.resolve().then(()=>endpoint.removeDraftAttachment(request.requestId,request.params)).then(response=>{
    if(!closing&&!failed)send(response);
   }).catch(()=>fail());
   pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-draft-image-read'){
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid draft image request.');
   seen.add(request.requestId);const base={protocol:1,kind:'ordinary-draft-image-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(()=>endpoint.readDraftImage(request.params)).then(result=>{if(!closing&&!failed)send({...base,result},true);},()=>{if(!closing&&!failed)send({...base,error:{code:'unavailable'}});}).catch(()=>fail());pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-project-declarations-read'){
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid project declaration read.');
   seen.add(request.requestId);const base={protocol:1,kind:'ordinary-project-declarations-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(()=>endpoint.readProjectDeclarations(request.params)).then(result=>{if(!closing&&!failed)send({...base,result});},()=>{if(!closing&&!failed)send({...base,error:{code:'unavailable'}});}).catch(()=>fail());pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-schedules-read'){
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid schedule inspection request.');
   seen.add(request.requestId);const base={protocol:1,kind:'ordinary-schedules-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(()=>endpoint.readSchedules(request.params)).then(result=>{if(!closing&&!failed)send({...base,result});},()=>{if(!closing&&!failed)send({...base,error:{code:'unavailable'}});}).catch(()=>fail());pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-imported-read'||request?.kind==='ordinary-imported-native-read'){
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid imported read request.');
   seen.add(request.requestId);const base={protocol:1,kind:'ordinary-imported-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(()=>endpoint.readImported(request.params,request.kind==='ordinary-imported-native-read'?historyReader(request.requestId,'ordinary-imported-page'):undefined)).then(result=>{if(!closing&&!failed)send({...base,result});},()=>{if(!closing&&!failed)send({...base,error:{code:'unavailable'}});}).catch(()=>fail());pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-personal-capability'){
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId||request.requestId.length>200||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid Personal capability request.');
   seen.add(request.requestId);const op=Promise.resolve().then(()=>source.personalAvailable()).then(available=>send({protocol:1,kind:'ordinary-personal-capability-response',generation,requestId:request.requestId,result:{available:available===true&&!personalRetired,offline:true}})).catch(()=>fail());pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='personal.view.response'||request?.kind==='personal.view.event'||request?.kind==='ordinary-personal-pins-result'){if(!negotiated||!personal||!personal.accept(request))throw Error('Invalid Personal view frame.');return;}
  if(request?.kind==='personal.native.request'){
   if(closing||!negotiated||personalRetired||pending.size+personalReverse>=MAX_IN_FLIGHT||seen.size>=100000||seen.has(request.requestId))throw Error('Personal request unavailable.');
   validatePersonalEnvelope(request,generation);const namespace=request.requestId.split('-')[1];if(personalNamespace!==null&&personalNamespace!==namespace||personalNamespace===null&&request.method!=='fixture')throw Error('Personal owner changed.');personalNamespace=namespace;seen.add(request.requestId);
   const base={protocol:2,generation,kind:'personal.native.response',domain:'personal',requestId:request.requestId,method:request.method};
   const budget={tryAcquire(size){if(closing||failed||!negotiated||!Number.isSafeInteger(size)||size<1||personalReverse>=32||pending.size+personalReverse>=MAX_IN_FLIGHT||bytes+personalReverseBytes+size>MAX_QUEUE_BYTES)return false;personalReverse++;personalReverseBytes+=size;return true;},release(size){personalReverse--;personalReverseBytes-=size;}};
   const op=Promise.resolve().then(async()=>{personal??=await source.openPersonal({namespace,send:frame=>{send(frame);return !failed;},budget,onFatal:fail});return personal.request(request);}).then(result=>{if(request.method==='close'&&result.confirmed===true&&result.persisted===true&&result.dirty===false&&result.unknown===false)personalRetired=true;if(!failed)send({...base,result});},error=>{if(!failed)send({...base,error:{code:['unknown','denied','stale','unavailable','busy'].includes(error?.code)?error.code:'unknown'}});}).catch(()=>fail());pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='spaces.protection.response'){if(!activeSpaces||!spacesKeys.accept(request))throw Error('Invalid Spaces protection response.');return;}
  if(request?.kind==='ordinary-spaces-publication-result'){
   if(!spacesPublication||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='applied,generation,kind,protocol,requestId,sequence'||request.requestId!==spacesPublication.requestId||request.sequence!==spacesPublication.sequence||typeof request.applied!=='boolean')throw Error('Invalid Spaces publication result.');const p=spacesPublication;spacesPublication=null;if(request.applied)p.resolve();else p.reject(Error('Spaces publication not confirmed.'));return;
  }
  if(request?.kind==='ordinary-spaces-request'){
   const p=request.params,fields={
    list:'operation',create:'displayName,name,operation,serial',select:'id,operation,serial',
    refresh:'operation,serial',openPage:'operation,pageId,serial',savePage:'body,expectedRevision,operation,pageId,serial,title',restorePage:'expectedRevision,operation,pageId,revision,serial',
    pageComments:'offset,operation,pageId,serial',comment:'operation,pageId,serial,text',resolveComment:'commentId,operation,pageId,resolved,serial'
   }[p?.operation];
   const pin=Object.hasOwn(request,'initialConnections');
   const reviewed=Object.hasOwn(request,'initialSnapshot');
   const frameKeys=reviewed?'generation,initialConnections,initialSnapshot,kind,params,protocol,requestId':pin?'generation,initialConnections,kind,params,protocol,requestId':'generation,kind,params,protocol,requestId';
   if(reviewed&&(!pin||p?.serial!==request.initialSnapshot?.serial||!Number.isSafeInteger(p.serial)||p.serial<1||
     !request.initialSnapshot||Object.keys(request.initialSnapshot).sort().join(',')!=='database,offset,pageId,serial,state'||Buffer.byteLength(JSON.stringify(request.initialSnapshot))>512))throw Error('Invalid native Spaces snapshot.');
   if(pin&&(p?.operation==='list'||typeof request.initialConnections!=='string'||!(/^(?:missing|[a-f0-9]{64})$/).test(request.initialConnections)))throw Error('Invalid initial Spaces revision.');
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!==frameKeys||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||!p||!fields||Object.keys(p).sort().join(',')!==fields||Buffer.byteLength(JSON.stringify(p))>800000||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid ordinary Spaces request.');
   seen.add(request.requestId);const base={protocol:1,kind:'ordinary-spaces-response',generation,requestId:request.requestId};if(activeSpaces){send({...base,error:{code:'rejected'}});return;}activeSpaces={id:request.requestId,operation:p.operation,sequence:0,keyBusy:false};
   const op=spacesKeys.run(request.requestId,async()=>{
    const owner=await source.openSpaces({keys:spacesKeys,publishFile:publishSpaces});
    if(pin&&owner.initialConnections!==request.initialConnections)throw Object.assign(Error('Review the current Spaces library.'),{code:'stale'});
    if(reviewed)await owner.resumeSnapshot(request.initialSnapshot);
    return owner.request(p);
   }).then(result=>{if(!failed)send({...base,result});},error=>{if(!failed)send({...base,error:{code:['rejected','stale','unknown'].includes(error?.code)?error.code:'unavailable'}});}).catch(()=>fail());
   pending.add(op);void op.finally(()=>{if(spacesPublication){spacesPublication.reject(Error('Spaces owner ended.'));spacesPublication=null;}activeSpaces=null;pending.delete(op);}).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-sites-publication-result'){
   if(!sitesPublication||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='applied,generation,kind,protocol,requestId,sequence'||request.requestId!==sitesPublication.requestId||request.sequence!==sitesPublication.sequence||typeof request.applied!=='boolean')throw Error('Invalid Sites publication result.');
   const p=sitesPublication;sitesPublication=null;if(request.applied)p.resolve();else p.reject(Error('Sites publication not confirmed.'));return;
  }
  if(request?.kind==='ordinary-sites-request'){
   const p=request.params;
   const siteShapes={previewOpen:['draftHash,id,operation,revision'],previewManifest:['draftHash,id,index,operation,revision,transferId'],previewChunk:['draftHash,id,index,offset,operation,revision,transferId'],previewRevoke:['draftHash,id,operation,revision,transferId'],list:['operation'],open:['id,operation,revision','file,id,operation,revision','draftHash,id,operation,revision','draftHash,file,id,operation,revision'],files:['draftHash,id,offset,operation,revision'],openFile:['draftHash,file,id,operation,pageId,revision'],create:['operation,revision,title','operation,revision,template,title'],save:['draftHash,id,operation,revision,text','draftHash,file,id,operation,revision,text'],versions:['draftHash,id,operation,revision'],versionRead:['draftHash,file,id,operation,revision,versionHash,versionId'],saveVersion:['draftHash,expectedLatest,id,label,operation,revision'],updateMetadata:['description,draftHash,id,operation,revision,title','description,draftHash,id,operation,revision,slug,title']};
   const keys=Object.keys(p??{}).sort().join(',');
   const fields=Object.hasOwn(siteShapes,p?.operation)&&siteShapes[p.operation].includes(keys)?keys:null;
   // A valid 64 KiB source may double when JSON-escaped. Reserve bounded route overhead.
   const paramLimit=p?.operation==='save'?144*1024:128*1024;
   const reviewed=Object.hasOwn(request,'nativeReview'),frameKeys=reviewed?'generation,kind,nativeReview,params,protocol,requestId':'generation,kind,params,protocol,requestId';
   if(reviewed&&(!request.nativeReview||Object.keys(request.nativeReview).sort().join(',')!=='revision,selection'||Buffer.byteLength(JSON.stringify(request.nativeReview))>4096))throw Error('Invalid native Sites review.');
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!==frameKeys||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||!p||!fields||Object.keys(p).sort().join(',')!==fields||Buffer.byteLength(JSON.stringify(p))>paramLimit||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid ordinary Sites request.');
   seen.add(request.requestId);const base={protocol:1,kind:'ordinary-sites-response',generation,requestId:request.requestId};if(activeSites){send({...base,error:{code:'rejected'}});return;}activeSites={id:request.requestId,operation:p.operation,sequence:0};
   const op=Promise.resolve().then(async()=>{const owner=await source.openSites({publishLocalFile:publishSites});return owner.request(p,request.nativeReview);}).then(result=>{if(!failed)send({...base,result});},error=>{if(!failed)send({...base,error:{code:['rejected','stale','unknown'].includes(error?.code)?error.code:'unavailable'}});}).catch(()=>fail());
   pending.add(op);void op.finally(()=>{cancelSites();activeSites=null;pending.delete(op);}).catch(()=>{});return;
  }
  if(request?.kind==='finance.protection.response'){if(!activeFinance||!financeKeys.accept(request))throw Error('Invalid Finance protection response.');return;}
  if(request?.kind==='ordinary-finance-insights-result'){
   const pending=financeRead,denied=Object.hasOwn(request,'error'),field=denied?'error':'result';
   if(!pending||pending.kind!==request.kind||pending.requestId!==request.requestId||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!==['generation','kind','protocol','requestId',field].sort().join(','))throw Error('Invalid Finance insights receipt.');
   const v=request[field];
   if(denied?!['stale','unavailable'].includes(v):pending.phase==='calculate'?v!==null&&(!v||Object.keys(v).join(',')!=='amounts'||!Array.isArray(v.amounts)||v.amounts.length>100||new Set(v.amounts).size!==v.amounts.length||v.amounts.some(s=>typeof s!=='string'||!/^\-?(?:0|[1-9]\d{0,15})$/.test(s)||!Number.isSafeInteger(Number(s)))):!v||typeof v!=='object'||Array.isArray(v))throw Error('Invalid Finance insights result.');
   financeRead=null;if(denied)pending.reject(Object.assign(Error('Finance insights unavailable.'),{code:v}));else pending.resolve(v);return;
  }
  if(request?.kind==='ordinary-finance-state-result'){
   const pending=financeRead,denied=Object.hasOwn(request,'error'),field=denied?'error':'result';
   if(!pending||pending.kind!==request.kind||pending.requestId!==request.requestId||request.protocol!==1||request.generation!==generation||
      Object.keys(request).sort().join(',')!==['generation','kind','protocol','requestId',field].sort().join(',')||
      (denied?!['rejected','stale','unavailable'].includes(request.error):pending.phase==='handoff'?request.result!==true:pending.phase==='activity'?!validColdActivity(request.result):!validColdState(request.result)))throw Error('Invalid native Finance state.');
   financeRead=null;
   if(denied)pending.reject(Object.assign(Error('Finance account state unavailable.'),{code:request.error}));else pending.resolve(request.result);
   return;
  }
  if(request?.kind==='ordinary-finance-transactions-result'){
   const pending=financeRead,denied=Object.hasOwn(request,'error'),field=denied?'error':'result';
   if(!pending||pending.kind!==request.kind||pending.requestId!==request.requestId||request.protocol!==1||request.generation!==generation||
      Object.keys(request).sort().join(',')!==['generation','kind','protocol','requestId',field].sort().join(','))throw Error('Invalid Finance page receipt.');
   const v=request[field];
   if(denied?!['rejected','stale','unavailable'].includes(v):v!==null&&(
      typeof v!=='object'||Object.keys(v).sort().join(',')!=='indices,nextCursor,total'||!Number.isSafeInteger(v.total)||v.total<0||v.total>25000||
      !Array.isArray(v.indices)||v.indices.length>Math.min(v.total,25)||new Set(v.indices).size!==v.indices.length||v.indices.some(i=>!Number.isSafeInteger(i)||i<0||i>=25000)||
      v.nextCursor!==null&&(typeof v.nextCursor!=='string'||!/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(v.nextCursor)||v.indices.length!==25)))throw Error('Invalid Finance page.');
   financeRead=null;
   if(denied)pending.reject(Object.assign(Error('Finance page unavailable.'),{code:v}));else pending.resolve(v);
   return;
  }
  if(request?.kind==='ordinary-finance-preview-result'){
   const pending=financeRead,denied=Object.hasOwn(request,'error'),field=denied?'error':'result';
   if(!pending||pending.kind!==request.kind||pending.requestId!==request.requestId||request.protocol!==1||request.generation!==generation||
      Object.keys(request).sort().join(',')!==['generation','kind','protocol','requestId',field].sort().join(',')||
      (denied?!['rejected','stale','unavailable'].includes(request.error):!validOrdinaryPreview(request.result)))throw Error('Invalid native Finance preview.');
   financeRead=null;
   if(denied)pending.reject(Object.assign(Error('Finance preview failed.'),{code:request.error}));else pending.resolve(request.result);
   return;
  }
  if(request?.kind==='ordinary-finance-import-result'){
   const pending=financeRead,denied=Object.hasOwn(request,'error'),field=denied?'error':'result';
   if(!pending||pending.kind!==request.kind||pending.requestId!==request.requestId||request.protocol!==1||request.generation!==generation||
      Object.keys(request).sort().join(',')!==['generation','kind','protocol','requestId',field].sort().join(','))throw Error('Invalid Finance import receipt.');
   const v=request[field];
   const counts=(key,max)=>Number.isSafeInteger(v[key])&&v[key]>=0&&v[key]<=max;
   if(denied?!['rejected','stale','unknown'].includes(v):!v||typeof v!=='object'||(pending.phase==='chunk'?
      Object.keys(v).join(',')!=='nextOffset'||!counts('nextOffset',16*1024*1024):
      Object.keys(v).sort().join(',')!=='added,duplicates,revision,sha256,transactionCount'||!counts('added',10000)||!counts('duplicates',10000)||!counts('transactionCount',25000)||!counts('revision',Number.MAX_SAFE_INTEGER)||!v.revision||typeof v.sha256!=='string'||!/^[a-f0-9]{64}$/.test(v.sha256)))throw Error('Invalid Finance import outcome.');
   financeRead=null;
   if(denied)pending.reject(Object.assign(Error('Finance import could not be confirmed.'),{code:v}));else pending.resolve(v);
   return;
  }
  if(['ordinary-finance-budget-result','ordinary-finance-removal-result'].includes(request?.kind)){
   const pending=financeRead,denied=Object.hasOwn(request,'error'),field=denied?'error':'result';
   if(!pending||pending.kind!==request.kind||pending.requestId!==request.requestId||request.protocol!==1||request.generation!==generation||
      Object.keys(request).sort().join(',')!==['generation','kind','protocol','requestId',field].sort().join(','))throw Error('Invalid private Finance mutation receipt.');
   const value=request[field],budget=request.kind==='ordinary-finance-budget-result';
   const count=(n,max)=>Number.isSafeInteger(n)&&n>=0&&n<=max;
   if(denied?!['rejected','stale','unknown'].includes(value):
      !value||!Number.isSafeInteger(value.revision)||value.revision<1||typeof value.sha256!=='string'||!/^[a-f0-9]{64}$/.test(value.sha256)||
      (budget?Object.keys(value).sort().join(',')!=='amountMinor,revision,sha256'||!count(value.amountMinor,1e11):
       Object.keys(value).sort().join(',')!=='accountCount,revision,sha256,sourceCount,transactionCount'||!count(value.sourceCount,16)||!count(value.accountCount,100)||!count(value.transactionCount,25000)))throw Error('Invalid Finance mutation outcome.');
   financeRead=null;
   if(denied)pending.reject(Object.assign(Error('Finance mutation could not be confirmed.'),{code:value}));else pending.resolve(value);
   return;
  }
  if(request?.kind==='ordinary-finance-summary-result'||request?.kind==='ordinary-finance-answer-result'){
   const pending=financeRead,denied=Object.hasOwn(request,'error');
   const answer=request.kind==='ordinary-finance-answer-result';
   const field=denied?'error':answer?'result':'summary';
   const fields=['generation','kind','protocol','requestId',field].sort().join(',');
   if(!pending||pending.kind!==request.kind||pending.requestId!==request.requestId||request.protocol!==1||
      request.generation!==generation||Object.keys(request).sort().join(',')!==fields)throw Error('Invalid private Finance read.');
   const value=request[field];
   if(denied){
    if(value!=='unavailable')throw Error('Invalid Finance denial.');
   }else if(answer){
    if(!value||Object.keys(value).sort().join(',')!=='answer,omitted'||typeof value.answer!=='string'||Buffer.byteLength(value.answer)>8192||
       !Number.isSafeInteger(value.omitted)||value.omitted<0||value.omitted>25000)throw Error('Invalid Finance answer.');
   }else if(value!==null&&(typeof value!=='object'||Array.isArray(value)))throw Error('Invalid Finance summary.');
   financeRead=null;
   if(denied)pending.reject(Error('Finance read unavailable.'));else pending.resolve(value);
   return;
  }
  if(request?.kind==='ordinary-finance-publication-result'){
   if(!financePublication||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='applied,generation,kind,protocol,requestId'||request.requestId!==financePublication.requestId||typeof request.applied!=='boolean')throw Error('Invalid Finance publication result.');
   const entry=financePublication;financePublication=null;if(request.applied)entry.resolve();else entry.reject(Error('Finance publication not confirmed.'));return;
  }
  if(request?.kind==='ordinary-finance-request'){
   const p=request.params,fields=['state','sources'].includes(p?.operation)?'operation':['csvBegin','filePreview'].includes(p?.operation)?'accountName,bytes,columns,currency,name,operation,positive,revision,sha256':p?.operation==='csvChunk'?'data,offset,operation,transferId':p?.operation==='csvPreview'?'operation,revision,transferId':p?.operation==='csvCancel'?'operation,transferId':p?.operation==='clearReview'?'operation,revision':p?.operation==='clearCancel'?'operation,reviewId,revision':p?.operation==='clearLocal'?'accountCount,budgetCount,operation,reviewId,revision,selection,sourceCount,transactionCount':p?.operation==='removeSource'?'accountCount,itemId,operation,revision,transactionCount':p?.operation==='overview'?'currency,month,operation,revision':p?.operation==='question'?'currency,month,operation,revision,topic':p?.operation==='budgetReview'?'category,currency,month,operation,revision':p?.operation==='budgetSet'?'amount,category,currency,expectedMinor,month,operation,revision':p?.operation==='preview'?ordinaryFinanceColumnFields(p,['accountName','currency','operation','positive','text']):p?.operation==='commit'?ordinaryFinanceColumnFields(p,['operation','previewId','revision']):p?.operation==='transactions'?[...(p.cursor===undefined?[]:['cursor']),...(p.filter===undefined?[]:['filter']),'operation','revision'].join(','):'';
   const capture=Object.hasOwn(request,'nativeImport');
   const paged=Object.hasOwn(request,'nativePage');
   const preview=Object.hasOwn(request,'nativePreview');
   const state=Object.hasOwn(request,'nativeState');
   const activity=Object.hasOwn(request,'nativeActivity');
   const insights=Object.hasOwn(request,'nativeInsights');
   if(insights&&(request.nativeInsights!==true||!['overview','question'].includes(p?.operation)))throw Error('Invalid Finance insights scope.');
   const basis=Object.hasOwn(request,'nativeBasis');
   const sourcesReviewed=Object.hasOwn(request,'nativeSourcesReviewed');
   const csvReview=Object.hasOwn(request,'nativeCsvReview');
   if(csvReview&&!basis)throw Error('Invalid native Finance import handoff.');
   if(basis&&request.nativeBasis!==true||sourcesReviewed&&(!basis||request.nativeSourcesReviewed!==true))throw Error('Invalid native Finance handoff.');
   const baseKeys=insights?'generation,kind,nativeInsights,params,protocol,requestId':activity?'generation,kind,nativeActivity,nativePage,params,protocol,requestId':state?'generation,kind,nativeState,params,protocol,requestId':preview?'generation,kind,nativeImport,nativePreview,params,protocol,requestId':capture?'generation,kind,nativeImport,params,protocol,requestId':paged?'generation,kind,nativePage,params,protocol,requestId':'generation,kind,params,protocol,requestId';
   const frameKeys=basis?[...baseKeys.split(','),'nativeBasis',...(sourcesReviewed?['nativeSourcesReviewed']:[]),...(csvReview?['nativeCsvReview']:[])].sort().join(','):baseKeys;
   if(activity&&(request.nativeActivity!==true||!paged||p?.operation!=='transactions'))throw Error('Invalid native Finance activity scope.');
   if(state&&(request.nativeState!==true||p?.operation!=='state'))throw Error('Invalid native Finance state scope.');
   if(preview&&(request.nativePreview!==true||!capture||!['preview','csvPreview','filePreview'].includes(p?.operation)))throw Error('Invalid native Finance preview scope.');
   if(p?.operation==='filePreview'&&!preview)throw Error('Missing native file preview scope.');
   if(paged&&(request.nativePage!==true||p?.operation!=='transactions'))throw Error('Invalid Finance pagination scope.');
   if(capture&&(request.nativeImport!==true||!['preview','csvPreview','filePreview','commit'].includes(p?.operation)))throw Error('Invalid Finance import scope.');
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!==frameKeys||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||!p||typeof p!=='object'||Array.isArray(p)||!fields||Object.keys(p).sort().join(',')!==fields||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid ordinary Finance request.');
   seen.add(request.requestId);const base={protocol:1,kind:'ordinary-finance-response',generation,requestId:request.requestId};if(activeFinance){send({...base,error:{code:'rejected'}});return;}activeFinance={id:request.requestId,operation:p.operation,nativeImport:capture,keyBusy:false};
   const nativeRead=(kind,payload)=>{
    const allowed=kind==='ordinary-finance-insights'?insights:kind==='ordinary-finance-state'?payload.params?.phase==='handoff'||state||activity&&payload.params?.phase==='activity':kind==='ordinary-finance-preview'?preview:kind==='ordinary-finance-transactions'?paged:kind==='ordinary-finance-import'?capture&&p.operation==='commit':kind==='ordinary-finance-removal'?['removeSource','clearLocal'].includes(p.operation):kind==='ordinary-finance-budget'?p.operation==='budgetSet':kind==='ordinary-finance-answer'?p.operation==='question':['overview','question','budgetReview'].includes(p.operation);
    if(closing||failed||financeRead||activeFinance?.id!==request.requestId||!allowed)throw Error('Finance operation unavailable.');
    return new Promise((resolve,reject)=>{
     financeRead={kind:kind+'-result',phase:payload.params?.phase,requestId:request.requestId,resolve,reject};
     try{send({protocol:1,kind,generation,requestId:request.requestId,...payload},true);}
     catch(error){financeRead=null;reject(error);}
    });
   };
   const op=financeKeys.run(request.requestId,async()=>{
    if(basis)await source.requireFinanceBasis(sourcesReviewed,request.nativeCsvReview);
    const readState=params=>nativeRead('ordinary-finance-state',{params});
    if(state){const result=await source.readFinanceState(readState);if(result!==null)return result;}
    if(insights){
     if(!Number.isSafeInteger(p.revision)||typeof p.month!=='string'||!/^\d{4}-(0[1-9]|1[0-2])$/.test(p.month)||typeof p.currency!=='string'||!/^[A-Z]{3}$/.test(p.currency)||p.operation==='question'&&!['spending','recurring','duplicates','balances'].includes(p.topic))throw Object.assign(Error('Invalid Finance insights selection.'),{code:'rejected'});
     const exchange=params=>nativeRead('ordinary-finance-insights',{params});
     const report=await source.readFinanceState(async scope=>{
      const amounts=await exchange({...scope,phase:'calculate',today:new Date().toISOString().slice(0,10),digits:currencyDigits(p.currency)});
      if(amounts===null)return null;
      const format=p.operation==='question'?formatMoney:formatOrdinaryMoney;
      const formatted=Object.fromEntries(amounts.amounts.map(key=>[key,format(Number(key),p.currency)]));
      return exchange({phase:'display',formatted});
     });
     if(report!==null)return report;
    }
    if(activity){
     const page=await source.readFinanceState(params=>readState({...params,phase:'activity',nativeOrder:nativeFinanceOrder()}));
     if(page!==null){
      const {negativeZero,...display}=page;
      display.rows=page.rows.map((r,i)=>({...r,formattedAmount:formatOrdinaryMoney(negativeZero.includes(i)?-0:r.amountMinor,r.currency)}));
      return display;
     }
    }
    const owner=await source.openFinance({keys:financeKeys,publishFile:publishFinance,confirmCold:readState});
    return owner.request(p,insights?undefined:params=>nativeRead('ordinary-finance-summary',{params}),formatted=>nativeRead('ordinary-finance-answer',{formatted}),params=>nativeRead('ordinary-finance-budget',{params}),params=>nativeRead('ordinary-finance-removal',{params}),capture?(bytes,digest)=>transferOrdinaryImport(bytes,digest,params=>nativeRead('ordinary-finance-import',{params})):undefined,paged?params=>nativeRead('ordinary-finance-transactions',{params}):undefined,preview?params=>nativeRead('ordinary-finance-preview',{params}):undefined);})
    .then(result=>{if(!failed)send({...base,result});},error=>{if(!failed)send({...base,error:{code:['rejected','stale','unknown'].includes(error?.code)?error.code:'unavailable'}});}).catch(()=>fail());
   pending.add(op);void op.finally(()=>{if(financePublication){financePublication.reject(Error('Finance owner ended.'));financePublication=null;}activeFinance=null;pending.delete(op);}).catch(()=>{});return;
  }
  if(['ordinary-work-render-start','ordinary-work-render-status','ordinary-work-render-cancel','ordinary-work-render-output','ordinary-work-render-chunk','ordinary-work-render-close'].includes(request?.kind)){
   const operation=request.kind.slice('ordinary-work-render-'.length),p=request.params,fields=operation==='start'?(['gif','pdf','png','jpeg','webp'].includes(p?.format)?'documentRevision,format,itemId,libraryRevision,sessionDirectory':'documentRevision,itemId,libraryRevision,sessionDirectory'):operation==='chunk'?'offset,renderId':'renderId';
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||!p||typeof p!=='object'||Array.isArray(p)||Object.keys(p).sort().join(',')!==fields||Buffer.byteLength(JSON.stringify(p))>8192||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid ordinary Work render request.');
   seen.add(request.requestId);const base={protocol:1,kind:request.kind+'-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(async()=>{const owner=await source.openWorkRender({publishWorkFile});return owner.request(operation,p);}).then(result=>{if(!failed)send({...base,result});},error=>{if(!failed)send({...base,error:{code:['rejected','unknown'].includes(error?.code)?error.code:'unavailable'}});}).catch(()=>fail());pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-work-paragraph-stage-result'){
   if(!publication?.paragraph||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,protocol,requestId,result'||request.requestId!==publication.requestId)throw Error('Invalid paragraph stage result.');
   const entry=publication;publication=null;
   if(request.result===null){entry.reject(Error('Native paragraph staging rejected.'));return;}
   if(!request.result||Object.keys(request.result).sort().join(',')!=='bytes,sha256'||!Number.isSafeInteger(request.result.bytes)||request.result.bytes<1||request.result.bytes>16*1024*1024||typeof request.result.sha256!=='string'||!/^[a-f0-9]{64}$/.test(request.result.sha256)){entry.reject(Error('Invalid paragraph receipt.'));throw Error('Invalid paragraph receipt.');}
   entry.resolve(request.result);return;
  }
  if(request?.kind==='ordinary-work-publication-result'){
   if(!publication||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='applied,generation,kind,protocol,requestId,sequence'||request.requestId!==publication.requestId||request.sequence!==publication.sequence||typeof request.applied!=='boolean')throw Error('Invalid Work publication result.');
   const entry=publication;publication=null;if(request.applied)entry.resolve();else entry.reject(Error('Work publication not confirmed.'));return;
  }
  if(request?.kind==='ordinary-work-create'){
   const p=request.params,keys=Object.keys(p??{}).sort();
   const importing=keys.join(',')==='reviewToken';
   if(closing||!negotiated||activeCreate||activeRename||!importing&&officeReader||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||!p||typeof p!=='object'||Array.isArray(p)||(importing?(typeof p.reviewToken!=='string'||!p.reviewToken||p.reviewToken.length>200||!officeReader):(keys.some(k=>!['kind','title','templateId','templateRevision'].includes(k))||!['kind','title'].every(k=>Object.hasOwn(p,k))||!['document','slides','motion','video','design','image'].includes(p.kind)||typeof p.title!=='string'||p.title!==p.title.trim()||!p.title||p.title.length>240||/[\u0000-\u001f]/.test(p.title)||p.templateId!==undefined&&(typeof p.templateId!=='string'||typeof p.templateRevision!=='string')||p.templateId===undefined&&p.templateRevision!==undefined))||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid ordinary Work create request.');
   seen.add(request.requestId);activeCreate={requestId:request.requestId,sequence:0};const base={protocol:1,kind:'ordinary-work-create-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(async()=>{const reader=importing?officeReader:await openWorkReader();return reader.create(p);}).then(async result=>{if(!failed){if(activeCreate.sequence!==4)throw Error('Incomplete Work creation publication.');if(importing){await officeReader?.close();officeReader=null;}send({...base,result});}},async error=>{if(!failed)send({...base,error:{code:['rejected','unknown'].includes(error?.code)?error.code:'unavailable'}});if(importing){try{await officeReader?.close();}finally{officeReader=null;}}}).catch(()=>fail()).finally(()=>{activeCreate=null;cancelPublication();});
   pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-work-office-import'){
   const p=request.params,phase=p?.phase,fields=phase==='begin'?'byteLength,fileName,phase,sha256':phase==='chunk'?'data,offset,phase,transferId':phase==='finish'?'phase,transferId':phase==='cancel'?p?.transferId!==undefined?'phase,transferId':'phase,reviewToken':'';
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||!p||typeof p!=='object'||Array.isArray(p)||!fields||Object.keys(p).sort().join(',')!==fields||Buffer.byteLength(JSON.stringify(p))>64*1024||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid ordinary Office import request.');
   seen.add(request.requestId);const base={protocol:1,kind:'ordinary-work-office-import-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(async()=>{if(phase==='begin'){if(officeReader)throw Object.assign(Error('Office import is already active.'),{code:'rejected'});officeReader=await openWorkReader();}if(!officeReader)throw Object.assign(Error('Office import is unavailable.'),{code:'rejected'});const result=await officeReader.officeImport(p);if(phase==='cancel'&&result.cancelled){await officeReader.close();officeReader=null;}return result;})
    .then(result=>{if(!failed)send({...base,result});},async error=>{if(phase==='begin'){try{await officeReader?.close();}finally{officeReader=null;}}if(!failed)send({...base,error:{code:error?.code==='rejected'?'rejected':'unavailable'}});}).catch(()=>fail());pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-work-rename'||request?.kind==='ordinary-work-edit-paragraph'){
   const edit=request.kind==='ordinary-work-edit-paragraph';
   const p=request.params;
   if(closing||!negotiated||activeRename||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||!p||typeof p!=='object'||Array.isArray(p)||Object.keys(p).sort().join(',')!==(edit?'blockId,documentRevision,itemId,libraryRevision,originalText,text':'documentRevision,itemId,libraryRevision,title')||typeof p.itemId!=='string'||typeof p.libraryRevision!=='string'||!Number.isSafeInteger(p.documentRevision)||p.documentRevision<0||(edit?(typeof p.blockId!=='string'||typeof p.originalText!=='string'||typeof p.text!=='string'||Buffer.byteLength(p.originalText)>4000||Buffer.byteLength(p.text)>4000):(typeof p.title!=='string'||p.title.length>240))||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid ordinary Work rename.');
   seen.add(request.requestId);activeRename={requestId:request.requestId,sequence:0,edit};
   const base={protocol:1,kind:edit?'ordinary-work-edit-paragraph-response':'ordinary-work-rename-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(async()=>{const reader=await openWorkReader();return edit?reader.editParagraph(p,stageWorkParagraph):reader.rename(p);})
    .then(result=>{if(!failed)send({...base,result});},error=>{if(!failed)send({...base,error:{code:error?.code==='rejected'?'rejected':'unknown'}});}).catch(()=>fail());
   pending.add(op);void op.finally(()=>{cancelPublication();activeRename=null;pending.delete(op);}).catch(()=>{});return;
  }
  if(['ordinary-work-editor-open','ordinary-work-editor-request','ordinary-work-editor-assets','ordinary-work-editor-mediaOpen','ordinary-work-editor-mediaRead','ordinary-work-editor-mediaClose','ordinary-work-editor-lifecycle','ordinary-work-editor-flushBegin','ordinary-work-editor-flushAwait','ordinary-work-editor-close'].includes(request?.kind)){
   const p=request.params,operation=request.kind.slice('ordinary-work-editor-'.length);
   const keys=operation==='open'?(p?.presentation===undefined?'documentRevision,itemId,libraryRevision,navigationEpoch,viewId':'documentRevision,itemId,libraryRevision,navigationEpoch,presentation,viewId'):operation==='request'?'navigationEpoch,request,viewId':operation==='assets'?'documentRevision,navigationEpoch,viewId':operation==='mediaOpen'?'assetId,documentRevision,navigationEpoch,viewId':operation==='mediaRead'?'length,navigationEpoch,offset,transferId,viewId':operation==='mediaClose'?'navigationEpoch,transferId,viewId':operation==='flushBegin'?'navigationEpoch,timeoutMs,viewId':operation==='flushAwait'?'flushId,navigationEpoch,viewId':'navigationEpoch,viewId';
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||!p||typeof p!=='object'||Array.isArray(p)||Object.keys(p).sort().join(',')!==keys||typeof p.viewId!=='string'||!/^[A-Za-z0-9_-]{1,128}$/.test(p.viewId)||!Number.isSafeInteger(p.navigationEpoch)||p.navigationEpoch<1||operation==='open'&&(typeof p.itemId!=='string'||typeof p.libraryRevision!=='string'||!Number.isSafeInteger(p.documentRevision)||p.documentRevision<0||p.presentation!==undefined&&!['read-only','editable'].includes(p.presentation))||operation==='request'&&(!p.request||typeof p.request!=='object'||Array.isArray(p.request))||operation==='assets'&&(!Number.isSafeInteger(p.documentRevision)||p.documentRevision<0)||operation==='flushBegin'&&(!Number.isSafeInteger(p.timeoutMs)||p.timeoutMs<1||p.timeoutMs>60000)||operation==='flushAwait'&&(typeof p.flushId!=='string'||!/^[A-Za-z0-9_-]{1,128}$/.test(p.flushId))||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid ordinary Work editor request.');
   seen.add(request.requestId);const base={protocol:1,kind:request.kind+'-response',generation,requestId:request.requestId};
   const writing=operation==='request'&&['work.document.commit','work.document.transfer.commit'].includes(p.request.method);
   if(writing&&activeRename){send({...base,error:{code:'rejected'}});return;}
   if(writing)activeRename={requestId:request.requestId,sequence:0};
   const op=Promise.resolve().then(async()=>{const reader=await openWorkReader();return operation==='open'?reader.editorOpen(p):operation==='request'?reader.editorRequest(p):operation==='assets'?reader.editorAssets(p):operation==='mediaOpen'?reader.editorMediaOpen(p):operation==='mediaRead'?reader.editorMediaRead(p):operation==='mediaClose'?reader.editorMediaClose(p):operation==='lifecycle'?reader.editorLifecycle(p):operation==='flushBegin'?reader.editorFlushBegin(p):operation==='flushAwait'?reader.editorFlushAwait(p):reader.editorClose(p);})
    .then(result=>{if(!failed)send({...base,result});},error=>{if(!failed)send({...base,error:{code:['rejected','unknown'].includes(error?.code)?error.code:'unavailable'}});}).catch(()=>fail());
   pending.add(op);void op.finally(()=>{if(writing){cancelPublication();activeRename=null;}pending.delete(op);}).catch(()=>{});return;
  }
  if(['ordinary-work-export-open','ordinary-work-export-chunk','ordinary-work-export-close'].includes(request?.kind)){
   const p=request.params,operation=request.kind.slice('ordinary-work-export-'.length),fields=operation==='open'?'documentRevision,format,itemId,libraryRevision':operation==='chunk'?'offset,transferId':'transferId';
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||Object.keys(request).sort().join(',')!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||!p||typeof p!=='object'||Array.isArray(p)||Object.keys(p).sort().join(',')!==fields||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid ordinary Work export request.');
   seen.add(request.requestId);const base={protocol:1,kind:request.kind+'-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(async()=>{const reader=await openWorkReader();return operation==='open'?reader.exportOpen(p):operation==='chunk'?reader.exportChunk(p):reader.exportClose(p);})
    .then(result=>{if(!failed)send({...base,result});},()=>{if(!failed)send({...base,error:{code:'unavailable'}});}).catch(()=>fail());
   pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='ordinary-work-request'){
   const keys=Object.keys(request).sort().join(',');
   if(closing||!negotiated||request.protocol!==1||request.generation!==generation||keys!=='generation,kind,params,protocol,requestId'||typeof request.requestId!=='string'||!request.requestId.length||request.requestId.length>200||!request.params||typeof request.params!=='object'||Array.isArray(request.params)||(['finance-example','brand-authority'].includes(request.params.operation)?Object.keys(request.params).join(',')!=='operation':request.params.operation==='finance-preview'?Object.keys(request.params).sort().join(',')!==ordinaryFinanceColumnFields(request.params,['currency','operation','positive','text']):request.params.operation==='asset-preview'?Object.keys(request.params).sort().join(',')!=='documentRevision,itemId,libraryRevision,operation,previewId':request.params.operation==='jobs'?Object.keys(request.params).some(key=>!['operation','cursor','revision','inspectJobId'].includes(key)):request.params.operation==='assets'?Object.keys(request.params).some(key=>!['operation','itemId','libraryRevision','documentRevision','query','cursor'].includes(key)):request.params.operation==='brands'?Object.keys(request.params).some(key=>!['operation','cursor','revision','id'].includes(key)):request.params.operation==='templates'?Object.keys(request.params).some(key=>!['operation','query','favorites','cursor','revision','id'].includes(key)):request.params.operation==='finish-document'?Object.keys(request.params).sort().join(',')!==(request.params.retainedPreview===true?'operation,retainedPreview,token':'editableParagraphs,moreParagraphs,moreText,operation,token'):['open','open-native'].includes(request.params.operation)?Object.keys(request.params).some(key=>!['operation','itemId','libraryRevision','documentRevision','cursor','paragraphCursor'].includes(key))||!['itemId','libraryRevision','documentRevision'].every(key=>Object.hasOwn(request.params,key)):Object.keys(request.params).some(key=>!['cursor','revision','pageSize','query','kind'].includes(key)))||seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Invalid ordinary Work read.');
   seen.add(request.requestId);
   const base={protocol:1,kind:'ordinary-work-response',generation,requestId:request.requestId};
   const op=Promise.resolve().then(async()=>{if(request.params.operation==='finance-example')return ordinaryFinanceExample(request.params);if(request.params.operation==='finance-preview')return ordinaryFinanceCsvPreview(request.params);const reader=await openWorkReader();if(request.params.operation==='brand-authority')return reader.brandAuthority();return request.params.operation==='asset-preview'?reader.assetPreview(request.params):request.params.operation==='jobs'?reader.jobs(request.params):request.params.operation==='assets'?reader.assets(request.params):request.params.operation==='brands'?reader.brands(request.params):request.params.operation==='templates'?reader.templates(request.params):request.params.operation==='finish-document'?reader.finishDocument(request.params):['open','open-native'].includes(request.params.operation)?reader.open(request.params.itemId,request.params.libraryRevision,request.params.documentRevision,request.params.cursor,request.params.paragraphCursor,request.params.operation==='open-native'):reader.read('work.library.read',request.params);})
    .then(result=>{if(!failed)send({...base,result});},()=>{if(!failed)send({...base,error:{code:'unavailable'}});}).catch(()=>fail());
   pending.add(op);void op.finally(()=>pending.delete(op)).catch(()=>{});return;
  }
  if(request?.kind==='speech-storage-result'){if(!speech)throw Error('Speech unavailable.');speech.receiveStorage(request);return;}
  if(request?.kind==='speech-request'){if(!speech||!negotiated||closing)throw Error('Speech unavailable.');const priority=request.method==='stop'||request.method==='revoke';if(speechPending>=(priority?8:4))throw Error('Speech request capacity.');speechPending++;const op=speech.request(request).catch(()=>fail());pending.add(op);void op.finally(()=>{speechPending--;pending.delete(op);}).catch(()=>{});return;}
  if(closing)throw Error('Data follows shutdown.');
  validateOrdinaryCodeRequest(request,generation,'ordinary-code-v1');
  if(!negotiated&&(request.method!=='hello'||negotiating))throw Error('Ordinary hello required.');
  if(seen.has(request.requestId)||seen.size>=100000||pending.size>=MAX_IN_FLIGHT)throw Error('Ordinary request capacity or duplicate.');seen.add(request.requestId);
  if(request.method==='hello'){if(negotiated||negotiating)throw Error('Duplicate ordinary hello.');negotiating=true;}
  if(request.method==='shutdown'){closing=true;cancelHistoryReads();cancelCheckpoint();cancelPublication();cancelFinance();}
  let heldCheckpoint;
  if(request.method==='code.checkpoint.restore'&&!activeCheckpoint&&preparedCheckpoint&&isDeepStrictEqual(request,preparedCheckpoint.request)){
   heldCheckpoint={capability:preparedCheckpoint.capability,publish:publishCheckpoint};preparedCheckpoint=null;
   activeCheckpoint={requestId:request.requestId,sequence:0};
  }
  const op=Promise.resolve().then(async()=>{if(request.method==='shutdown'){try{await speech?.close();}catch(e){await source.closeSource();throw e;}}return endpoint.request(request,heldCheckpoint,nativeHistory?historyReader(request.requestId,nativeHistory):undefined);}).then(async response=>{if(!failed){if(request.method==='hello'&&response.error)throw Error('Ordinary hello rejected.');send(response);if(request.method==='hello'){negotiated=true;negotiating=false;if(earlyEvent){send(earlyEvent);earlyEvent=null;}}}if(request.method==='shutdown'){input.pause?.();off();await drained();input.destroy?.();}}).catch(()=>fail());
  pending.add(op);void op.finally(()=>{if(heldCheckpoint){cancelCheckpoint();activeCheckpoint=null;}pending.delete(op);}).catch(()=>{});
 }
 input.on('data',chunk=>{if(failed)return;try{for(const request of decoder.push(chunk))receive(request);}catch{fail();}});
 input.on('end',()=>{if(failed)return;try{decoder.finish();}catch{fail();return;}if(!closing)fail();});
 input.on('error',fail);output.on('error',fail);
 return Object.freeze({close,get failed(){return failed;}});
}
