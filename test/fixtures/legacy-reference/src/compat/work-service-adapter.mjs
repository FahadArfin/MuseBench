import {randomUUID,createHash} from 'node:crypto';
import {WORK_LIMITS} from '../shared/work-limits.mjs';
import {validateWorkAssetOrigin} from '../shared/work-documents.mjs';
import {projectWorkJobDiagnostics} from '../shared/work-job-diagnostics.mjs';
import {WORK_METHODS,WORK_COMMANDS,WORK_CHUNK_BYTES,WORK_INLINE_BYTES,validateWorkRequest,isWorkMutation,projectWorkLibraryItem,workFault as fault} from '../shared/native-work-protocol.mjs';

const digest=bytes=>createHash('sha256').update(bytes).digest('hex');
const copy=value=>structuredClone(value);
const EDITOR_METHODS=new Set(['work.document.read','work.document.readChunk','work.document.commit','work.document.transfer.begin','work.document.transfer.chunk','work.document.transfer.commit','work.document.transfer.cancel','work.item.command','work.assets.command','work.jobs.command']);
const EDITOR_COMMANDS=new Set(['versions','checkpoint','restore','sources','mediaDerivative','mediaDerivatives','propose','proposals','applyProposal','discardProposal','stopProposal','assets','exportCapabilities','export','present','presenterSlide','closePresenter']);

function pickFields(value,fields) {
  if(!value||typeof value!=='object'||Array.isArray(value))return {};
  return Object.fromEntries(fields.filter(key=>Object.hasOwn(value,key)&&value[key]!==undefined).map(key=>[key,copy(value[key])]));
}

function assetOrigin(value) {
  try {
    let projected=value;
    if(value&&typeof value==='object') {
      projected=pickFields(value,['type','providerId','model','requestId','prompt','referenceAssetIds','sourceItemId','sourceRevision']);
      projected.settings=pickFields(value.settings,['count','size','aspect','voice','language','speed','duration']);
      if(value.settings?.mask) {
        const mask=value.settings.mask;
        projected.settings.mask=pickFields(mask,['version','sourceAssetId','width','height','inverted','feather']);
        if(Array.isArray(mask.strokes))projected.settings.mask.strokes=mask.strokes.map(stroke=>({
          ...pickFields(stroke,['mode','radius']),
          points:Array.isArray(stroke?.points)?stroke.points.map(point=>pickFields(point,['x','y'])):[],
        }));
      }
    }
    // Existing source validation retains provenance without accepting unknown nested fields.
    return validateWorkAssetOrigin(projected);
  }catch{return undefined;}
}

function assetSummary(asset) {
  const result={};
  for(const [key,max]of Object.entries({id:128,assetId:128,hash:64,name:255,mediaType:128,storageRef:512})) {
    if(typeof asset?.[key]==='string'&&asset[key].length<=max&&!asset[key].includes('\0'))result[key]=asset[key];
  }
  for(const key of ['id','assetId'])if(result[key]!==undefined&&!/^[a-zA-Z0-9_-]{1,128}$/.test(result[key]))delete result[key];
  if(!/^[a-f0-9]{64}$/.test(result.hash??''))delete result.hash;
  if(!/^originals\/[a-f0-9]{64}\.[a-z0-9]{2,5}$/.test(result.storageRef??'')||!result.storageRef?.startsWith(`originals/${result.hash}.`))delete result.storageRef;
  for(const key of ['bytes','width','height','duration','usageCount']) {
    if(typeof asset?.[key]==='number'&&Number.isFinite(asset[key])&&asset[key]>=0)result[key]=asset[key];
  }
  for(const key of ['favorite','missing'])if(typeof asset?.[key]==='boolean')result[key]=asset[key];
  for(const key of ['addedAt','lastUsedAt']) {
    if(typeof asset?.[key]==='string'&&asset[key].length<=128&&Number.isFinite(Date.parse(asset[key])))result[key]=asset[key];
  }
  const origin=assetOrigin(asset?.origin);
  if(origin!==undefined)result.origin=origin;
  return result;
}

function assetResponse(result) {
  if(result?.id!==undefined||result?.assetId!==undefined)return assetSummary(result);
  const safe=pickFields(result,['cancelled','canceled','removed','preservedForHistory']);
  // Import/relink commits the source document. Preserve its compact receipt;
  // callers can read that revision when they need the full validated snapshot.
  if(typeof result?.document?.id==='string'&&/^[a-zA-Z0-9_-]{1,128}$/.test(result.document.id)
    &&Number.isSafeInteger(result.revision)&&result.revision>=0&&result.document.revision===result.revision) {
    safe.itemId=result.document.id;
    safe.revision=result.revision;
  }
  if(Array.isArray(result?.assets))safe.assets=result.assets.map(assetSummary);
  if(result?.asset)safe.asset=assetSummary(result.asset);
  if(Array.isArray(result?.errors))safe.errors=result.errors.map(error=>({
    name:typeof error.name==='string'?error.name.slice(0,200):'Asset',
    error:typeof error.error==='string'?error.error.slice(0,1000):'Asset import failed.',
  }));
  return safe;
}

/** The caller owns the services and supplies only explicitly available studio capabilities.
 * registerOwner is a native-host API, not a transport method. No grant originates in page JSON.
 * Lifecycle integration can register this adapter's revokeOwner/close hooks once in the host.
 */
export function createWorkServiceAdapter({work,studio,lifecycle,generation,studioCapabilities=[],renderIntegration,now=Date.now,ttlMs=60_000,suppressTransientTransferInvalidation=false,readTransferHead}={}) {
  if(!work||typeof generation!=='string'||!generation)throw fault('rejected','Work service and generation are required.');
  const owners=new Map(),handles=new Map(),seen=new Set(),listeners=new Set(),pending=new Set();
  const available=new Set(studioCapabilities);let closed=false,revision=0,bytesReserved=0;
  const emit=()=>{revision++;const event={generation,revision:String(revision),domain:'work'};for(const listener of listeners)try{listener(event);}catch{ /* Observers cannot interrupt persistence. */ }};
  const off=work.subscribeInvalidations?work.subscribeInvalidations(emit):work.subscribe?.(emit);
  const offReady=renderIntegration?.subscribeReady?.(emit);
  const remove=handle=>{const h=handles.get(handle);if(h){bytesReserved-=h.reserved??0;handles.delete(handle);}};
  const prune=()=>{for(const [id,h]of handles)if(h.expires<=now())remove(id);};
  function saveHandle(owner,value,reserved=0){prune();if(handles.size>=64||bytesReserved+reserved>32*1024*1024)throw fault('rejected','Work snapshot/staging budget exhausted.');const handle=randomUUID();handles.set(handle,{...value,owner,expires:now()+ttlMs,reserved});bytesReserved+=reserved;return handle;}
  function getHandle(owner,handle,kind){prune();const value=handles.get(handle);if(!value)throw fault('stale','Work handle expired or was revoked.');if(value.owner!==owner)throw fault('denied','Foreign Work handle.');if(value.kind!==kind)throw fault('rejected','Wrong Work handle kind.');return value;}
  function registerOwner({ownerId,role,itemId,revision:grantRevision,methods,commands}={}) {
    if(closed||typeof ownerId!=='string'||!ownerId||ownerId.length>128||owners.has(ownerId)||owners.size>=128||!['native','editor','worker'].includes(role))throw fault('denied','Invalid or duplicate Work owner.');
    methods??=role==='native'?WORK_METHODS:[];commands??=role==='native'?Object.values(WORK_COMMANDS).flat():[];
    if(!Array.isArray(methods)||methods.some(m=>!WORK_METHODS.includes(m))||!Array.isArray(commands)||commands.some(c=>!Object.values(WORK_COMMANDS).flat().includes(c)))throw fault('denied','Unknown Work grant.');
    if(role!=='native'&&(typeof itemId!=='string'||!work.getItem(itemId)))throw fault('denied','Work owner needs a current item.');
    if(role==='editor'&&(methods.some(m=>!EDITOR_METHODS.has(m))||commands.some(c=>!EDITOR_COMMANDS.has(c))))throw fault('denied','Editor grant exceeds item authority.');
    if(role==='worker'&&(commands.length||methods.some(m=>!['work.document.read','work.document.readChunk'].includes(m))))throw fault('denied','Workers may read committed snapshots only.');
    if(grantRevision!==undefined&&(!Number.isSafeInteger(grantRevision)||grantRevision<0)||role==='worker'&&grantRevision===undefined)throw fault('denied','Workers require a frozen source revision.');
    const capability=randomUUID(),owner={ownerId,role,itemId,revision:grantRevision,capability,methods:new Set(methods),commands:new Set(commands)};owners.set(ownerId,owner);
    return {generation,ownerId,role,capability,...(itemId?{itemId}:{}),...(grantRevision!==undefined?{revision:grantRevision}:{})};
  }
  function revokeOwner(ownerId){renderIntegration?.revokeOwner(ownerId);const owner=owners.get(ownerId);owners.delete(ownerId);for(const [id,h]of handles)if(h.owner===owner)remove(id);}
  function authorize(context,method,params){
    if(closed||context?.generation!==generation)throw fault('stale','Work generation is no longer current.');
    const owner=owners.get(context.ownerId);
    if(!owner||owner.capability!==context.capability||owner.role!==context.role||owner.itemId!==context.itemId||owner.revision!==context.revision||!owner.methods.has(method))throw fault('denied','Work owner or method is not granted.');
    if(params.type&&!owner.commands.has(params.type))throw fault('denied','Work command is not granted.');
    if(owner.role!=='native'&&!['work.document.readChunk','work.document.transfer.chunk','work.document.transfer.commit','work.document.transfer.cancel'].includes(method)&&params.itemId!==owner.itemId)throw fault('denied','Work item is outside this owner grant.');
    if(owner.revision!==undefined&&method==='work.document.read'&&params.revision!==owner.revision)throw fault('denied','Read revision exceeds the frozen snapshot grant.');
    return owner;
  }
  function bounded(owner,result,{budget=WORK_INLINE_BYTES,documentOnly=false,mutation=false}={}) {
    try {
      const text=JSON.stringify(result);
      if(Buffer.byteLength(text)<=budget)return copy(result);
      if(Buffer.byteLength(text)>WORK_LIMITS.maxDocumentBytes+WORK_INLINE_BYTES) {
        throw fault('rejected','Work result exceeds snapshot limits.');
      }
      // Only document.read has a document-only stream. Commands preserve their
      // whole envelope, including review tokens, import reports and item IDs.
      const snapshot=documentOnly?JSON.stringify(result.document):text;
      const bytes=Buffer.from(snapshot),totalBytes=bytes.length;
      const handle=saveHandle(owner,{kind:'read',bytes,revision:result.revision??null},totalBytes);
      return {handle,totalBytes,sha256:digest(snapshot),revision:result.revision??null,recovered:result.recovered??false};
    }catch(error) {
      if(!mutation)throw error;
      // This helper runs only after the sole writer returned successfully. A
      // receipt allocation/serialization failure cannot become a write rejection.
      emit();
      throw fault('unknown','Work operation completed but its result could not be delivered. Read current state before any new action; do not replay.',{
        currentRevision:result?.revision??result?.document?.revision,
        itemId:result?.itemId??result?.document?.id,
      });
    }
  }
  async function commit(owner,p){
    if(!p.itemId||!Number.isSafeInteger(p.expectedRevision))throw fault('rejected','A current item and expected revision are required.');
    // Managed assets require the studio's unchanged-identity/hash checks, never the bare store.
    const assetEdit=p.operations?.some(op=>op.type==='replaceAssets');
    if(assetEdit)return studioCall(owner,{type:'commit',...p});
    return work.commitWorkEdit(p);
  }
  async function studioCall(owner,p){
    if(!studio?.dispatch||!available.has(p.type))throw fault('unavailable','This Work studio capability is unavailable in the current host.');
    if(['cancelJob','retryJob','openJob'].includes(p.type)){
      if(!p.itemId||!available.has('jobs'))throw fault('denied','Job operations require an owned item.');
      const listed=await studio.dispatch({type:'jobs',itemId:p.itemId});
      if(!listed.jobs?.some(job=>job.id===p.jobId&&job.itemId===p.itemId))throw fault('denied','Job is outside this item.');
      if(owners.get(owner.ownerId)!==owner)throw fault('stale','Work owner was revoked before job dispatch.');
      const result=await (renderIntegration?renderIntegration.dispatch(owner,p,()=>studio.dispatch({type:p.type,jobId:p.jobId})):studio.dispatch({type:p.type,jobId:p.jobId}));
      return p.type==='openJob'?result:{...result,diagnostics:projectWorkJobDiagnostics(result)};
    }
    // Source presenter API is singleton; retain native owner/item binding in this boundary.
    if(['presenterSlide','closePresenter'].includes(p.type)){
      if(presenter?.owner!==owner||presenter.itemId!==p.itemId)throw fault('denied','Foreign presenter session.');
      const result=await studio.dispatch(p.type==='presenterSlide'?{type:p.type,index:p.index}:{type:p.type});
      if(p.type==='closePresenter')presenter=null;return result;
    }
    const result=await (renderIntegration?renderIntegration.dispatch(owner,p,()=>studio.dispatch(p)):studio.dispatch(p));
    if(p.type==='jobs')return {...result,jobs:result.jobs.map(job=>({...job,diagnostics:projectWorkJobDiagnostics(job)}))};
    if(p.type==='present')presenter={owner,itemId:p.itemId};
    if(WORK_COMMANDS['work.assets.command'].includes(p.type))return assetResponse(result);
    // Legacy Electron URL grants belong to its own webContents. The retained native
    // editor must receive fresh owner/epoch-bound asset authority from W4 instead.
    if(result&&typeof result==='object'){
      const safe=copy(result);delete safe.assetAccessToken;
      for(const d of [...(safe.derivatives??[]),...(safe.derivative?[safe.derivative]:[])])delete d.url;
      return safe;
    }
    return result;
  }
  let presenter=null;
  async function perform(owner,method,p){
    if(method==='work.library.read'){
      let snapshot,offset=0;
      const queryKey=JSON.stringify([p.query??'',p.kind??'',p.sort??'updated',p.pageSize??100]);
      if(p.cursor){
        snapshot=getHandle(owner,p.cursor,'library');
        if(p.revision!==snapshot.revision||queryKey!==snapshot.query||p.libraryView!==snapshot.libraryView)throw fault('stale','Library cursor parameters changed.');
        offset=snapshot.offset;
        remove(p.cursor);
      }else{
        if(p.revision!==undefined&&p.revision!==String(revision))throw fault('stale','Library revision changed.');
        let items=work.getLibrarySummaries?.()??work.getState().items.map(projectWorkLibraryItem);
        const query=p.query?.toLowerCase();
        if(query)items=items.filter(item=>item.title.toLowerCase().includes(query));
        if(p.kind)items=items.filter(item=>item.kind===p.kind);
        const date=p.sort==='created'?'createdAt':'updatedAt';
        items.sort((a,b)=>(p.sort==='title'?a.title.localeCompare(b.title):String(b[date]).localeCompare(String(a[date])))||a.id.localeCompare(b.id));
        snapshot={kind:'library',revision:String(revision),items,query:queryKey,libraryView:p.libraryView};
      }
      const pageSize=p.pageSize??100,items=[];let pageBytes=256;
      for(const item of snapshot.items.slice(offset,offset+pageSize)){const size=Buffer.byteLength(JSON.stringify(item))+1;if(pageBytes+size>WORK_INLINE_BYTES)break;items.push(item);pageBytes+=size;}
      if(!items.length&&offset<snapshot.items.length)throw fault('rejected','Work item metadata exceeds the page budget.');
      if(!p.cursor&&p.libraryView){
        // A new search replaces this view's previous result. Other owners and views keep their frozen pages.
        for(const [id,prior] of handles)if(prior.owner===owner&&prior.kind==='library'&&prior.libraryView===p.libraryView)remove(id);
      }
      const next=offset+items.length;
      return {revision:snapshot.revision,items,nextCursor:next<snapshot.items.length?saveHandle(owner,{...snapshot,offset:next},snapshot.reserved??Buffer.byteLength(JSON.stringify(snapshot.items))):null};
    }
    if(method==='work.document.read'){
      if(!p.itemId)throw fault('rejected','A Work item is required.');
      const result=await work.readWorkDocument(p.itemId,p.revision===undefined?undefined:{revision:p.revision});
      return bounded(owner,result,{budget:p.inlineBudget??WORK_INLINE_BYTES,documentOnly:true});
    }
    if(method==='work.document.readChunk'){
      const h=getHandle(owner,p.handle,'read');if(!Number.isSafeInteger(p.cursor)||p.cursor<0||p.cursor!== (h.cursor??0))throw fault('stale','Unexpected snapshot cursor.');
      const bytes=h.bytes,start=p.cursor;let end=Math.min(bytes.length,start+WORK_CHUNK_BYTES);while(end<bytes.length&&(bytes[end]&0xc0)===0x80)end--;
      const text=bytes.subarray(start,end).toString('utf8'),nextCursor=end<bytes.length?end:null;h.cursor=end;if(nextCursor===null)remove(p.handle);return {text,nextCursor,revision:h.revision};
    }
    if(method==='work.document.commit') {
      const result=await commit(owner,p);
      return bounded(owner,result,{mutation:true});
    }
    if(method==='work.document.transfer.begin'){
      if(!p.itemId||!Number.isSafeInteger(p.expectedRevision)||!Number.isSafeInteger(p.totalBytes)||p.totalBytes<1||p.totalBytes>WORK_LIMITS.maxDocumentBytes||!/^[a-f0-9]{64}$/.test(p.sha256??''))throw fault('rejected','Invalid staged Work edit size/hash/revision.');
      const current=await (readTransferHead?readTransferHead(p):work.readWorkDocument(p.itemId));if(current.revision!==p.expectedRevision)throw fault('CONFLICT','Work revision changed.',{currentRevision:current.revision});
      return {handle:saveHandle(owner,{kind:'transfer',...p,chunks:[],received:0},p.totalBytes),nextCursor:0};
    }
    if(method.startsWith('work.document.transfer.')){
      const h=getHandle(owner,p.handle,'transfer');
      if(method.endsWith('.cancel')){remove(p.handle);return {cancelled:true};}
      if(method.endsWith('.chunk')){const bytes=typeof p.text==='string'?Buffer.byteLength(p.text):0;if(!bytes||bytes>WORK_CHUNK_BYTES||p.cursor!==h.received||h.received+bytes>h.totalBytes||Buffer.from(p.text).toString('utf8')!==p.text)throw fault('rejected','Invalid staged chunk/cursor.');h.chunks.push(p.text);h.received+=bytes;return {nextCursor:h.received};}
      remove(p.handle);const text=h.chunks.join('');if(h.received!==h.totalBytes||digest(text)!==h.sha256)throw fault('rejected','Incomplete Work edit or hash mismatch.');
      let operations;try{operations=JSON.parse(text);}catch{throw fault('rejected','Staged edits must be JSON operations.');}
      const result=await commit(owner,{itemId:h.itemId,expectedRevision:h.expectedRevision,operations,origin:h.origin??'user'});
      return bounded(owner,result,{mutation:true});
    }
    switch(p.type){
      case 'create':return bounded(owner,await work.createDocument(p),{mutation:true});
      case 'select':{const state=await work.dispatch({type:'select',id:p.itemId});if(state.error)throw fault('rejected','Work selection failed.');return {selectedItemId:p.itemId};}
      case 'rename':return bounded(owner,await commit(owner,{itemId:p.itemId,expectedRevision:p.expectedRevision,operations:[{type:'rename',title:p.title}]}),{mutation:true});
      case 'versions':return bounded(owner,await work.listWorkVersions(p.itemId));
      case 'checkpoint':return work.checkpointWorkVersion(p);
      case 'restore':return bounded(owner,await work.restoreWorkVersion(p),{mutation:true});
      default:return bounded(owner,await studioCall(owner,p),{mutation:isWorkMutation(method,p)});
    }
  }
  async function request(context,method,input={}) {
    if(Buffer.byteLength(JSON.stringify(input))>WORK_INLINE_BYTES) {
      throw fault('rejected','Inline Work request exceeds budget; stage edits in chunks.');
    }
    const params=copy(validateWorkRequest(method,input));
    const owner=authorize(context,method,params);
    const mutation=isWorkMutation(method,params);
    if(typeof context.requestId!=='string'||!context.requestId||context.requestId.length>200) {
      throw fault('rejected','A bounded request ID is required.');
    }
    const key=context.requestId;
    if(seen.has(key)||seen.size>=100_000||pending.size>=32) {
      throw fault('rejected','Duplicate request ID or request budget exhausted.');
    }
    seen.add(key);
    const operation=(async()=>{
      try {
        const result=await perform(owner,method,params);
        if(owners.get(owner.ownerId)!==owner||closed) {
          throw fault(mutation?'unknown':'stale',mutation
            ?'Work mutation dispatched before disconnect; inspect current revision before any new action.'
            :'Work owner was revoked.');
        }
        if(mutation&&!(suppressTransientTransferInvalidation&&['work.document.transfer.begin','work.document.transfer.chunk','work.document.transfer.cancel'].includes(method)))emit();
        return result;
      }catch(error) {
        if(mutation&&(owners.get(owner.ownerId)!==owner||closed)) {
          throw fault('unknown','Work mutation outcome is unknown after disconnect; do not replay.');
        }
        throw error;
      }
    })();
    pending.add(operation);
    try{return await operation;}finally{pending.delete(operation);}
  }
  const unregister=lifecycle?.registerWorkService?.({generation,revokeOwner,close});
  async function close(){if(closed)return;closed=true;for(const ownerId of owners.keys())revokeOwner(ownerId);off?.();offReady?.();unregister?.();await renderIntegration?.close();await Promise.allSettled([...pending]);listeners.clear();}
  return {request,registerOwner,revokeOwner,currentRevision:()=>String(revision),discardRead(context,handle){const owner=owners.get(context.ownerId);if(!owner||owner.capability!==context.capability)throw fault('denied','Work owner unavailable.');getHandle(owner,handle,'read');remove(handle);},subscribeInvalidations(listener){listeners.add(listener);return()=>listeners.delete(listener);},close};
}
