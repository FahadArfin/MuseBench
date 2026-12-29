import {randomUUID} from 'node:crypto';
import {NATIVE_FILE_CHUNK_BYTES,validNativeFileName} from './native-file-transfer.mjs';
import {codeRecordRevision,createCodePager,projectCodeRead} from './rust-code-projection.mjs';

export const importPreviewReads=Object.freeze(['code.import.read','code.import.search']);
export const importPreviewMutations=Object.freeze(['code.import.prepare','code.import.confirm','code.import.discard']);
const stale=()=>Object.assign(Error('Conversation preview is no longer available.'),{code:'stale'});
const displayText=value=>value.replaceAll('\0','\uFFFD').toWellFormed();
function nativeMessageText(message){
 let text=message.text.slice(0,3072);
 if(text.length<message.text.length&&/[\uD800-\uDBFF]$/.test(text)&&/^[\uDC00-\uDFFF]/.test(message.text.slice(text.length)))text=text.slice(0,-1);
 return displayText(text);
}

const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
const unavailable=()=>Object.assign(Error('Conversation import unavailable.'),{code:'unavailable'});
const summary=row=>({id:row.id,title:row.title,format:row.format,messageCount:row.messageCount,textBytes:row.textBytes,indexTerms:row.indexTerms,omittedMessages:row.omittedMessages,omittedBlocks:row.omittedBlocks,snippet:row.snippet,duplicate:row.duplicate});

// Private, one-shot staging owner. The caller supplies bytes from a native
// picker-held file, never a path. The original controller re-reads only the
// generated, identity-checked private stage during prepare and confirm.
export function createOrdinaryConversationImport({generation,source,openTransfer,assertCurrent,prepare,command,acquire,assertLease,commit,release,forgetPreview=()=>{}}){
 let transfer,stage,busy=false,closed=false,unknown=false,timer;
 const pager=createCodePager({generation});
 const live=row=>!closed&&stage===row&&row.live&&source.readCodeSelection().selection===row.selection;
 async function cleanup(){
  const row=stage;if(!row)return;
  stage=null;row.live=false;clearTimeout(timer);timer=null;
  if(row.id)forgetPreview(row.id);
  let confirmed=true;
  try{if(row.preview)await command({type:'discard',token:row.preview.token});}catch{confirmed=false;}
  try{if(row.asset&&(await row.asset.release()).cleanup!=='confirmed')confirmed=false;}catch{confirmed=false;}
  try{if((await transfer.revoke(row.cap)).cleanup!=='confirmed')confirmed=false;}catch{confirmed=false;}
  if(!confirmed){unknown=true;throw unavailable();}
 }
 async function close(){closed=true;clearTimeout(timer);if(stage)await cleanup();if(transfer)await transfer.close();if(unknown)throw unavailable();}
 async function expire(row){
  if(stage!==row)return;
  row.live=false;
  if(busy){timer=setTimeout(()=>void expire(row),1000);timer.unref?.();return;}
  try{await cleanup();}catch{unknown=true;}
 }
 function arm(row,ms){clearTimeout(timer);timer=setTimeout(()=>void expire(row),ms);timer.unref?.();}
 function assertPreviewToken(token){
  if(!stage?.preview||!live(stage)||unknown||stage.id!==token||Date.now()>=stage.expires)throw stale();
 }
 async function prepareRow(row){
  const sealed=await transfer.finish(row.cap,{transferId:row.transferId});
  row.asset=await transfer.claimCodeFile(row.cap,{grant:sealed.grant,purpose:'codeConversation'});
  row.preview=await prepare(await row.asset.conversationSource());
  await row.asset.beginConversationReview();await assertCurrent();
  if(!live(row)||!Array.isArray(row.preview.conversations)||row.preview.conversations.length>2000||row.preview.sourceDigest!==row.sha256)throw unavailable();
  row.expires=Date.parse(row.preview.expiresAt);if(!Number.isFinite(row.expires)||Date.now()>=row.expires)throw unavailable();
  row.id=randomUUID();arm(row,row.expires-Date.now());
 }
 function publicPreview(row,original){
  const preview=projectCodeRead('code.import.prepare',original);
  preview.token=row.id;
  preview.sourceName=displayText(preview.sourceName);
  for(const conversation of preview.conversations){
   conversation.title=displayText(conversation.title);
   conversation.snippet=displayText(conversation.snippet);
  }
  return preview;
 }
 async function mutate(method,p,{check,assertBound,started,publish}){
  if(closed||busy||unknown)throw unavailable();
  const row=stage;
  const preparing=method==='code.import.prepare';
  function bound(){
   assertBound();
   if(!row||!live(row)||p.expected.selection!==row.selection)throw stale();
   if(!preparing)assertPreviewToken(p.token);
  }
  bound();
  if(preparing&&(row.preview||p.sourceCapability!==row.transferId))throw stale();
  if(method==='code.import.confirm'&&(!p.ids.length||new Set(p.ids).size!==p.ids.length||p.ids.some(id=>!row.preview.conversations.some(c=>c.id===id))))throw stale();
  busy=true;
  let preparingOwnedTransfer=false;
  try{
   await check();bound();
   let value;
   if(preparing){
    preparingOwnedTransfer=true;
    await prepareRow(row);
    row.public=true;
    value=publicPreview(row,row.preview);
   }else if(method==='code.import.confirm'){
    const result=await command({type:'confirm',token:row.preview.token,ids:p.ids},{
     beforeCommit:async()=>{await row.asset.verify();await check();bound();},
     assertCommit:()=>{bound();started();return true;},
    });
    await row.asset.verify();
    if(result.imported+result.skipped!==p.ids.length||result.ids.length!==result.imported||result.preview.token!==row.preview.token||result.preview.sourceDigest!==row.sha256)throw unavailable();
    forgetPreview(row.id);
    row.preview=result.preview;
    value={imported:result.imported,skipped:result.skipped,ids:result.ids,preview:publicPreview(row,result.preview)};
   }else if(method==='code.import.discard'){
    started();await cleanup();await check();assertBound();
    return publish({token:p.token,discarded:true});
   }else throw unavailable();
   await check();bound();
   assertPreviewToken(row.id);
   return publish(value);
  }catch(failure){
   if(preparingOwnedTransfer){
    try{await cleanup();}catch{unknown=true;started();throw unavailable();}
   }
   throw failure;
  }finally{busy=false;}
 }
 async function read(method,params){
  const row=stage;
  function assertPreview(){
   if(!row?.preview||!live(row)||unknown||row.id!==params.token||Date.now()>=row.expires)throw stale();
  }
  if(busy)throw unavailable();
  assertPreview();busy=true;
  try{
   await assertCurrent();assertPreview();
   let value;
   if(method==='code.import.search'){
    const matches=await command({type:'search',token:row.preview.token,query:params.query});
    const rows=projectCodeRead(method,matches);
    for(const match of rows){
     match.title=displayText(match.title);
     match.snippet=displayText(match.snippet);
    }
    value=pager.page(rows,{owner:row.id,query:codeRecordRevision(params.query),revision:codeRecordRevision(rows),cursor:params.cursor,pageSize:params.pageSize});
   }else if(method==='code.import.read'){
    const {id,messageId,offset,before,limit}=params;
    let result;
    try{result=await command({type:'preview',token:row.preview.token,id,messageId,offset,before,limit});}
    catch{assertPreview();throw Object.assign(Error('Invalid conversation preview page.'),{code:'invalid'});}
    value=projectCodeRead(method,result);
    for(const message of value.messages)message.text=nativeMessageText(message);
   }else throw unavailable();
   await assertCurrent();assertPreview();
   return {value,assertPreview};
  }finally{busy=false;}
 }
 async function request(input,requestId){
  if(closed||busy||unknown||stage?.public&&input?.phase!=='begin')throw unavailable();
  busy=true;let dispatched=false,lease,keepPrior=!!stage?.public;
  try{
   if(input?.phase==='begin'){
    if(!exact(input,['phase','selection','name','bytes','sha256'])||typeof input.selection!=='string'||!input.selection||input.selection.length>4096||!validNativeFileName(input.name)||!(/\.(json|zip|md|txt)$/i.test(input.name))||!Number.isSafeInteger(input.bytes)||input.bytes<1||input.bytes>128*1024*1024||!/^[a-f0-9]{64}$/.test(input.sha256??''))throw unavailable();
    await assertCurrent();if(source.readCodeSelection().selection!==input.selection)throw unavailable();
    keepPrior=false;
    if(stage)await cleanup();
    transfer??=await openTransfer();
    const row={selection:input.selection,sha256:input.sha256,live:true,preview:null,asset:null};
    row.cap=transfer.registerCode({generation,ownerId:'native-code-1',windowId:'ordinary-conversation-import',documentEpoch:0,sourceRevision:'0',itemId:null},()=>live(row));stage=row;
    const result=await transfer.begin(row.cap,{purpose:'codeConversation',name:input.name,totalBytes:input.bytes,sha256:input.sha256});
    row.transferId=result.transferId;arm(row,60000);
    return {phase:'begun',transferId:row.transferId};
   }
   const row=stage;if(!row||!live(row))throw unavailable();await assertCurrent();
   if(input?.phase==='chunk'){
    if(!exact(input,['phase','transferId','offset','data'])||input.transferId!==row.transferId||!Number.isSafeInteger(input.offset)||input.offset<0||typeof input.data!=='string'||input.data.length>Math.ceil(NATIVE_FILE_CHUNK_BYTES/3)*4)throw unavailable();
    const result=await transfer.chunk(row.cap,{transferId:row.transferId,offset:input.offset,data:input.data});arm(row,60000);return {phase:'chunk',offset:result.offset};
   }
   if(input?.phase==='prepare'){
    if(!exact(input,['phase','transferId'])||input.transferId!==row.transferId||row.preview)throw unavailable();
    await prepareRow(row);return {phase:'preview',id:row.id,total:row.preview.conversations.length,skipped:row.preview.skippedConversations,textBytes:row.preview.textBytes};
   }
   if(input?.phase==='page'){
    if(!exact(input,['phase','id','offset'])||input.id!==row.id||!Number.isSafeInteger(input.offset)||input.offset<0||input.offset>=row.preview.conversations.length)throw unavailable();
    return {phase:'page',id:row.id,offset:input.offset,rows:row.preview.conversations.slice(input.offset,input.offset+20).map(summary),total:row.preview.conversations.length};
   }
   if(input?.phase==='message'){
    if(!exact(input,['phase','id','item','index','offset'])||input.id!==row.id||!Number.isSafeInteger(input.index)||input.index<0||!Number.isSafeInteger(input.offset)||input.offset<0)throw unavailable();
    const item=row.preview.conversations.find(v=>v.id===input.item);
    if(!item||input.index>=item.messageCount)throw unavailable();
    const messageId='m'+input.index;
    const page=await command({type:'preview',token:row.preview.token,id:item.id,messageId,offset:input.offset});
    await assertCurrent();
    const message=page?.messages?.[0];
    if(!live(row)||page.total!==item.messageCount||page.messages.length!==1||message.id!==messageId||message.offset!==input.offset||input.offset>=message.textLength||!['user','assistant'].includes(message.role))throw unavailable();
    // Offsets refer to the original UTF-16 text. Keep a supplementary character together across native pages.
    return {phase:'message',id:row.id,item:item.id,index:input.index,total:page.total,offset:input.offset,length:message.textLength,role:message.role,text:nativeMessageText(message)};
   }
   if(input?.phase==='confirm'){
    if(!exact(input,['phase','id','ids'])||input.id!==row.id||!Array.isArray(input.ids)||input.ids.length<1||input.ids.length>100||new Set(input.ids).size!==input.ids.length||input.ids.some(id=>typeof id!=='string'||!row.preview.conversations.some(v=>v.id===id)))throw unavailable();
    await row.asset.verify();await assertCurrent();if(!live(row))throw unavailable();
    lease=await acquire(requestId);if(!lease||assertLease(lease)!==true||!live(row))throw unavailable();
    const guard={beforeCommit:async()=>{await row.asset.verify();await assertCurrent();},assertCommit:()=>live(row)&&assertLease(lease)===true};
    dispatched=true;const result=await command({type:'confirm',token:row.preview.token,ids:input.ids},guard);
    await row.asset.verify();await assertCurrent();if(!live(row)||!Number.isSafeInteger(result.imported)||!Number.isSafeInteger(result.skipped))throw unavailable();
    if(commit(lease,{requestId,method:'ordinary.conversation.import'})!==true)throw unavailable();
    await cleanup();return {phase:'confirmed',imported:result.imported,skipped:result.skipped};
   }
   if(input?.phase==='discard'&&exact(input,['phase','id'])&&input.id===row.id){await cleanup();return {phase:'discarded'};}
   throw unavailable();
  }catch(e){if(!keepPrior)try{await cleanup();}catch{unknown=true;}if(dispatched)unknown=true;if(unknown)throw Object.assign(Error('Conversation import outcome is unconfirmed.'),{code:'unknown'});throw unavailable();}finally{if(lease)release(lease);busy=false;}
 }
 return Object.freeze({request,read,mutate,assertPreviewToken,close});
}
