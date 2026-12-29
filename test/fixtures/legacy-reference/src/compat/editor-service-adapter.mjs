import {createEditorContextAuthority} from './editor-context-authority.mjs';
import {EDITOR_CONTEXT_METHODS} from '../shared/native-editor-context-protocol.mjs';
import {randomBytes,randomUUID} from 'node:crypto';
import {createWorkAssetAccess,createWorkAssetHandler,workAssetAddress} from '../../electron/work-assets-protocol.mjs';
import {EDITOR_DOCUMENT_URL,EDITOR_FRAME_BYTES,EDITOR_WORK_METHODS,EDITOR_LIFECYCLE_METHODS,EDITOR_DRAFT_METHODS,parseEditorRequest,validateEditorGrant} from '../shared/native-editor-protocol.mjs';
import {isWorkMutation,workFault as fault} from '../shared/native-work-protocol.mjs';
import {createHostRetainedDrafts} from './editor-retained-drafts.mjs';

/** Host API only. actualSource comes from the native top-document callback, never from
 * page JSON or transport params. A remote view must not be wired to this adapter.
 * registerView/revokeView/assetUrl/requestFlush/lifecycleState are native-owned.
 * readRevision is an injected sole-writer read, never a page-supplied callback. */
export function createEditorServiceAdapter({work,generation,assetStore,resolveDerivative,readRevision,readDocument,contextAuthority,allowPinnedCurrentRead=false}={}) {
  if(!work||typeof generation!=='string'||!generation)throw fault('rejected','Editor requires a Work authority.');
  const views=new Map(),epochs=new Map(),unknownOwners=new Set(),contextClosings=new Set(),assets=createWorkAssetAccess(),drafts=createHostRetainedDrafts();let closed=false,inflight=0,queuedBytes=0;
  const live=record=>!closed&&views.get(record.viewId)===record;
  function sourceRecord(source) {
    const record=views.get(source?.viewId);
    if(!record||!live(record)||source.generation!==generation||source.navigationEpoch!==record.navigationEpoch
      ||source.url!==EDITOR_DOCUMENT_URL||source.topFrame!==true)throw fault('denied','Editor callback source is not current.');
    return record;
  }
  function registerView({viewId,navigationEpoch,itemId,kind,methods,commands=[]}) {
    validateEditorGrant({viewId,navigationEpoch,itemId,methods,commands});
    if(closed||views.has(viewId)||views.size>=32||navigationEpoch<=(epochs.get(viewId)??0)||epochs.size>=4096&&!epochs.has(viewId))throw fault('denied','Editor view or epoch is unavailable.');
    const ownerId=`editor-${randomUUID()}`;
    const context=work.registerOwner({ownerId,role:'editor',itemId,methods:methods.filter(method=>EDITOR_WORK_METHODS.includes(method)),commands});
    const token=randomBytes(32).toString('base64url');
    const record={viewId,navigationEpoch,itemId,kind,methods:new Set(methods),commands:new Set(commands),token,context,seen:new Set(),readers:new Set(),streams:new Set(),revokeListeners:new Set(),editSequence:0,retainedSequence:null,dirty:false,savedSequence:null,savedRevision:null,pendingMutations:0,transfers:new Map(),outcomeUnknown:false,flush:null};
    if(contextAuthority)record.contextAuthority=createEditorContextAuthority({...contextAuthority,resolveAsset:async(id,document)=>{sourceRecord({generation,viewId,navigationEpoch,url:EDITOR_DOCUMENT_URL,topFrame:true});const asset=document.assets.find(value=>value.id===id);if(!asset)throw fault('denied','Presenter asset is outside the captured document.');const read=await assetStore.read({itemId,assetId:id,hash:asset.hash});return {bytes:read.buffer,mediaType:asset.mediaType};},snapshot:async()=>{
      const actual={generation,viewId,navigationEpoch,url:EDITOR_DOCUMENT_URL,topFrame:true},before=lifecycleState(actual);
      if(before.outcomeUnknown||before.pendingTransfers||before.pendingDrafts||before.pendingMutations>1)throw fault('rejected','Editor snapshot is not acknowledged.');
      let document;
      if(before.dirty){
        if(before.retainedSequence!==before.editSequence)throw fault('rejected','Editor retained sequence is not current.');
        const list=drafts.list(record,{kind:record.kind}),owned=list.filter(value=>value.recoverable&&value.editSequence===before.editSequence&&value.baseRevision===before.savedRevision);
        if(owned.length!==1)throw fault('stale','Editor retained snapshot is unavailable.');const row=owned[0];let text='',cursor=0;
        while(cursor<row.totalBytes){const chunk=drafts.readChunk(record,{draftId:row.draftId,cursor});text+=chunk.text;cursor+=Buffer.byteLength(chunk.text);}document=JSON.parse(text);
      }else{if(!readDocument)throw fault('unavailable','Authoritative context snapshot unavailable.');document=await readDocument(itemId);}
      const authoritative=await readRevision?.({itemId});
      if(authoritative!==document.revision)throw fault('stale','Authoritative Work revision changed before editor context capture.');
      if(!live(record)||JSON.stringify(lifecycleState(actual))!==JSON.stringify(before)||document.id!==itemId||document.kind!==record.kind||document.revision!==before.savedRevision)throw fault('stale','Editor snapshot changed during context capture.');
      return {generation,viewId,navigationEpoch,itemId,revision:document.revision,editSequence:before.editSequence,document};
    }});
    drafts.register(record);
    views.set(viewId,record);epochs.set(viewId,navigationEpoch);
    return {generation,viewId,navigationEpoch,itemId,methods:[...methods],commands:[...commands],token};
  }
  function revokeView(viewId) {
    const record=views.get(viewId);if(!record)return;
    if(record.methods.has('editor.draft.finish')&&(record.outcomeUnknown||record.pendingMutations||record.transfers.size))unknownOwners.add(record.context.ownerId);
    const contextClose=record.contextAuthority?.revoke().catch(error=>{unknownOwners.add(record.context.ownerId);throw error;});if(contextClose){contextClosings.add(contextClose);void contextClose.finally(()=>contextClosings.delete(contextClose)).catch(()=>{});}views.delete(viewId);drafts.revoke(record);work.revokeOwner(record.context.ownerId);assets.revokeOwner(record.context.ownerId);
    if(record.flush){clearTimeout(record.flush.timer);record.flush.reject(fault('unknown','Editor revoked before flush settled.'));record.flush=null;}
    for(const listener of record.revokeListeners)try{listener();}catch{}record.revokeListeners.clear();
    for(const controller of record.streams)controller.error(Error('Editor asset revoked'));
    for(const reader of record.readers)void reader.cancel().catch(()=>{});record.readers.clear();record.streams.clear();record.seen.clear();return contextClose;
  }
  function settled(record){return !record.outcomeUnknown&&!record.pendingMutations&&!record.transfers.size&&!drafts.pending(record)&&record.savedSequence===record.editSequence&&Number.isSafeInteger(record.savedRevision);}
  function lifecycleState(source){const r=sourceRecord(source);return {editSequence:r.editSequence,dirty:r.dirty,savedSequence:r.savedSequence,savedRevision:r.savedRevision,pendingMutations:r.pendingMutations,pendingTransfers:r.transfers.size,pendingDrafts:drafts.pending(r),retainedSequence:r.retainedSequence,pendingAssetStreams:r.streams.size,outcomeUnknown:r.outcomeUnknown,flushState:r.flush?(r.flush.expired?'unknown':'pending'):'idle'};}
  function recoveryList(source,params){return drafts.list(sourceRecord(source),params);}
  function recoveryChunk(source,params){return drafts.readChunk(sourceRecord(source),params);}
  function shutdownState(){const cache=drafts.shutdownState(),records=[...views.values()].filter(r=>r.methods.has('editor.draft.finish')),dirtyViews=records.filter(r=>r.dirty).length,pendingMutations=records.reduce((n,r)=>n+r.pendingMutations+r.transfers.size,contextClosings.size),unknownViews=new Set([...unknownOwners,...records.filter(r=>r.outcomeUnknown||r.flush?.expired).map(r=>r.context.ownerId)]).size;return {...cache,dirtyViews,pendingMutations,unknownViews,blocked:cache.blocked||!!dirtyViews||!!pendingMutations||!!unknownViews};}
  function requestFlush(source,{timeoutMs=30000}={}){
    const record=sourceRecord(source);
    if(typeof readRevision!=='function'||!record.methods.has('editor.flush.completed'))throw fault('unavailable','Authoritative editor flush is unavailable.');
    if(record.flush||record.outcomeUnknown)throw fault('unknown','Previous editor work has not settled.');
    if(!Number.isSafeInteger(timeoutMs)||timeoutMs<1||timeoutMs>60000)throw fault('rejected','Invalid flush deadline.');
    let resolve,reject;const completion=new Promise((ok,fail)=>{resolve=ok;reject=fail;});completion.catch(()=>{});
    const ticket={flushId:randomUUID(),resolve,reject,expired:false};
    // Expiry rejects the original close attempt but retains the ticket/fence. A late
    // verified receipt can settle work, never resume that timed-out close attempt.
    ticket.timer=setTimeout(()=>{ticket.expired=true;reject(fault('unknown','Editor flush deadline elapsed without settlement.'));},timeoutMs);
    record.flush=ticket;return {flushId:ticket.flushId,completion};
  }
  async function lifecycle(record,method,p){
    if(EDITOR_DRAFT_METHODS.includes(method))return drafts.request(record,method,p);
    if(p.editSequence<record.editSequence)throw fault('stale','Editor edit sequence is stale.');
    if(method==='editor.dirty.changed'){
      if(p.dirty&&record.methods.has('editor.draft.finish')&&(p.editSequence!==record.editSequence||record.retainedSequence!==p.editSequence))throw fault('rejected','Dirty sequence requires exact host-retained draft proof.');
      if(!p.dirty&&(p.editSequence!==record.editSequence||!settled(record)))throw fault('rejected','Clean state requires an observed commit for the latest edit.');
      if(!p.dirty&&record.methods.has('editor.draft.finish')){
        if(typeof readRevision!=='function')throw fault('unavailable','Authoritative clean verification is unavailable.');
        const revision=await readRevision({itemId:record.itemId});
        if(!live(record)||p.editSequence!==record.editSequence||!settled(record))throw fault('stale','Editor changed during clean verification.');
        if(revision!==record.savedRevision)throw fault('conflict','Authoritative Work revision changed.');
        drafts.removeCommitted(record);
      }
      record.editSequence=p.editSequence;record.dirty=p.dirty;
      return {acknowledged:true,editSequence:p.editSequence,dirty:p.dirty};
    }
    if(p.editSequence!==record.editSequence)throw fault('stale','Editor edit sequence was not acknowledged.');
    if(method==='editor.selection.changed')return {acknowledged:true,editSequence:p.editSequence};
    const ticket=record.flush;
    if(!ticket||ticket.flushId!==p.flushId)throw fault('denied','Flush ticket is not current.');
    if(record.dirty||!settled(record)||p.revision!==record.savedRevision)throw fault('rejected','Editor flush lacks current persistence proof.');
    const revision=await readRevision({itemId:record.itemId});
    if(!live(record)||record.flush!==ticket||record.editSequence!==p.editSequence||record.dirty||!settled(record)||record.savedRevision!==p.revision)throw fault('stale','Editor changed while checking flush.');
    if(!Number.isSafeInteger(revision)||revision<0||revision!==p.revision)throw fault('conflict','Authoritative Work revision changed.');
    drafts.removeCommitted(record);clearTimeout(ticket.timer);record.flush=null;
    if(!ticket.expired)ticket.resolve({status:'confirmed',editSequence:p.editSequence,revision});
    return {acknowledged:true,editSequence:p.editSequence,revision};
  }
  async function request(actualSource,raw) {
    const request=parseEditorRequest(raw),record=sourceRecord(actualSource);
    if(request.generation!==generation||request.viewId!==record.viewId||request.navigationEpoch!==record.navigationEpoch||request.itemId!==record.itemId||request.token!==record.token
      ||!record.methods.has(request.method)||request.params.type&&!record.commands.has(request.params.type)
      ||request.params.itemId!==undefined&&request.params.itemId!==record.itemId)throw fault('denied','Editor request exceeds its grant.');
    const bytes=Buffer.byteLength(raw);
    if(record.seen.has(request.requestId)||record.seen.size>=4096||inflight>=32||queuedBytes+bytes>8*1024*1024)throw fault('rejected','Editor receipt or request budget exhausted.');
    record.seen.add(request.requestId);inflight++;queuedBytes+=bytes;
    const contextual=EDITOR_CONTEXT_METHODS.includes(request.method),mutation=contextual?!['editor.context.brands','editor.context.presenterDisplays'].includes(request.method):isWorkMutation(request.method,request.params);
    // A transfer persists the draft at begin, even if newer edits arrive before commit.
    const editSequence=record.editSequence,stagedSequence=record.transfers.get(request.params.handle);
    if(mutation)record.pendingMutations++;
    try {
      if(contextual){if(!record.contextAuthority)throw fault('unavailable','Editor contextual authority unavailable.');return await record.contextAuthority.request(request.method,request.params);}
      if(mutation&&['editor.draft.begin','work.document.commit','work.document.transfer.begin'].includes(request.method))record.contextAuthority?.changed();
      if(EDITOR_LIFECYCLE_METHODS.includes(request.method))return await lifecycle(record,request.method,request.params);
      // W1 receipts are global to the sole writer; page IDs are local to one view.
      const result=await work.request({...record.context,requestId:`${record.context.ownerId}:${request.requestId}`},request.method,request.params);
      if(!live(record))throw fault(mutation?'unknown':'stale','Editor was revoked before delivery. Read current state; never replay a mutation.');
      if(Buffer.byteLength(JSON.stringify(result))>EDITOR_FRAME_BYTES)throw fault(mutation?'unknown':'rejected','Editor response exceeds frame budget.');
      if(request.method==='work.document.transfer.begin')record.transfers.set(result.handle,editSequence);
      if(['work.document.transfer.cancel','work.document.transfer.commit'].includes(request.method))record.transfers.delete(request.params.handle);
      // A selected versioned read is a clean baseline only when the retained
      // source separately confirms that it is still the authoritative head.
      // Historical reads alone must never authorize a later clean/flush receipt.
      let currentRead=request.method==='work.document.read'&&request.params.revision===undefined;
      if(allowPinnedCurrentRead===true&&request.method==='work.document.read'&&request.params.revision!==undefined&&typeof readRevision==='function'&&request.params.revision===result.revision&&record.editSequence===0&&!record.dirty&&!record.pendingMutations){
        const authoritative=await readRevision({itemId:record.itemId});
        currentRead=live(record)&&authoritative===result.revision&&record.editSequence===0&&!record.dirty&&!record.pendingMutations;
      }
      const savedSequence=request.method==='work.document.commit'?editSequence:request.method==='work.document.transfer.commit'?stagedSequence:currentRead&&record.editSequence===0&&!record.dirty&&!record.pendingMutations?0:undefined;
      if(savedSequence!==undefined&&Number.isSafeInteger(result.revision)&&result.revision>=0){record.savedSequence=savedSequence;record.savedRevision=result.revision;if(!record.kind&&result.document)record.kind=result.document.kind;}
      if(['work.document.commit','work.document.transfer.commit'].includes(request.method)&&savedSequence!==undefined&&Number.isSafeInteger(result.revision)&&result.revision>=0)drafts.observeCommit(record,savedSequence,result.revision);
      return result;
    }catch(error){if(mutation&&error.code==='unknown'){record.outcomeUnknown=true;if(record.methods.has('editor.draft.finish'))unknownOwners.add(record.context.ownerId);}throw error;}
    finally{if(mutation)record.pendingMutations--;inflight--;queuedBytes-=bytes;}
  }
  function assetUrl(actualSource,{itemId,assetId,hash,thumbnail=false,derivative}={}) {
    const record=sourceRecord(actualSource);
    if(itemId!==record.itemId)throw fault('denied','Foreign editor asset.');
    if(typeof assetId!=='string'||!/^[A-Za-z0-9_-]{1,128}$/.test(assetId)||typeof thumbnail!=='boolean')throw fault('rejected','Invalid managed asset identity.');
    const url=new URL(`musebench-work-asset://asset/${encodeURIComponent(itemId)}/${encodeURIComponent(assetId)}`);
    if(!/^[A-Za-z0-9_-]{1,128}$/.test(itemId))throw fault('unavailable','The existing managed asset store does not support this Work item identity.');
    if(hash!==undefined)url.searchParams.set('hash',hash);if(thumbnail)url.searchParams.set('thumbnail','1');if(derivative!==undefined)url.searchParams.set('derivative',derivative);
    if(!workAssetAddress(url.href))throw fault('rejected','Invalid managed asset identity.');
    url.searchParams.set('access',assets.grant({itemId,ownerId:record.context.ownerId}));return url.href;
  }
  async function assetRequest(actualSource,request) {
    if(!['GET','HEAD','OPTIONS'].includes(request.method))return new Response(null,{status:405});
    let record;try{record=sourceRecord(actualSource);}catch{return new Response(null,{status:403});}
    const address=workAssetAddress(request.url);if(!address)return new Response(null,{status:404});
    const params=new URL(request.url).searchParams;
    if([...params.keys()].some(key=>params.getAll(key).length!==1))return new Response(null,{status:404});
    const expected=assets.grant({itemId:record.itemId,ownerId:record.context.ownerId});
    if(address.itemId!==record.itemId||params.get('access')!==expected)return new Response(null,{status:403});
    const handler=createWorkAssetHandler({store:assetStore,resolveDerivative,authorize:(req,item)=>live(record)&&item===record.itemId&&assets.authorize(req,item)});
    const response=await handler(request);
    if(!live(record)){await response.body?.cancel();return new Response(null,{status:403});}
    if(!response.body)return response;
    const reader=response.body.getReader();record.readers.add(reader);
    let streamController;
    const body=new ReadableStream({start(controller){streamController=controller;record.streams.add(controller);},async pull(controller){
      try{
        if(!live(record))throw Error('Editor asset revoked');
        const part=await reader.read();if(!live(record))throw Error('Editor asset revoked');
        if(part.done){record.readers.delete(reader);record.streams.delete(controller);controller.close();}else controller.enqueue(part.value);
      }catch(error){record.readers.delete(reader);record.streams.delete(controller);controller.error(error);void reader.cancel().catch(()=>{});}
    },cancel(){record.readers.delete(reader);record.streams.delete(streamController);return reader.cancel();}});
    return new Response(body,{status:response.status,headers:response.headers});
  }
  function close(){if(closed)return;if(shutdownState().blocked)throw fault('unknown','Host shutdown is blocked by retained or incomplete editor drafts.');const owners=[...views.keys()].map(revokeView);closed=true;assets.close();epochs.clear();return Promise.all(owners);}
  function subscribeViewRevocation(source,listener){const record=sourceRecord(source);if(typeof listener!=='function'||record.revokeListeners.size>=8)throw fault('rejected','Invalid editor revocation listener');record.revokeListeners.add(listener);return()=>record.revokeListeners.delete(listener);}
  return {registerView,revokeView,request,requestFlush,lifecycleState,recoveryList,recoveryChunk,shutdownState,assetUrl,assetRequest,subscribeViewRevocation,close};
}
