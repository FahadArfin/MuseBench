import {identifier,HostError} from '../shared/native-host-protocol.mjs';
import {EDITOR_DOCUMENT_URL,EDITOR_FRAME_BYTES,validateEditorGrant,parseEditorRequest} from '../shared/native-editor-protocol.mjs';
import {createWorkAssetServer} from './work-asset-server.mjs';

const exact=(value,fields)=>value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).length===fields.length&&fields.every(key=>Object.hasOwn(value,key));
const reject=()=>{throw new HostError('rejected','Invalid native editor operation.');};
const shapes={register:['viewId','navigationEpoch','itemId','methods','commands'],dispatch:['source','request'],flushBegin:['source','timeoutMs'],flushAwait:['source','flushId'],lifecycle:['source'],assets:['source','documentRevision'],revoke:['viewId'],shutdownState:[]};
function source(value,generation){
  if(!exact(value,['generation','viewId','navigationEpoch','url','topFrame']))reject();
  identifier(value.viewId,'view ID');
  if(value.generation!==generation||value.url!==EDITOR_DOCUMENT_URL||value.topFrame!==true||!Number.isSafeInteger(value.navigationEpoch)||value.navigationEpoch<1)throw new HostError('denied','Native editor source is not current.');
  return value;
}
/** This envelope is admitted solely on the inherited native pipe. It is never a
 * public Work domain request and is not admitted by the page-facing adapter. */
export function validateEditorEnvelope(value,generation){
  if(!exact(value,['protocol','generation','kind','domain','requestId','method','params'])||value.protocol!==2||value.generation!==generation||value.kind!=='editor.native.request'||value.domain!=='editor'||!/^editor-[1-9][0-9]*-[1-9][0-9]*$/.test(value.requestId)||!Object.hasOwn(shapes,value.method)||!exact(value.params,shapes[value.method])||Buffer.byteLength(JSON.stringify(value))>EDITOR_FRAME_BYTES)reject();
  const p=value.params;
  if(Object.hasOwn(p,'source'))source(p.source,generation);
  if(value.method==='register')validateEditorGrant(p);
  if(value.method==='dispatch')parseEditorRequest(JSON.stringify(p.request));
  if(value.method==='revoke')identifier(p.viewId,'view ID');
  if(value.method==='flushBegin'&&(!Number.isSafeInteger(p.timeoutMs)||p.timeoutMs<1||p.timeoutMs>60000))reject();
  if(value.method==='flushAwait')identifier(p.flushId,'flush ID');
  if(value.method==='assets'&&(!Number.isSafeInteger(p.documentRevision)||p.documentRevision<0))reject();
  return value;
}
export function editorHostError(error){const code=['denied','stale','conflict','unknown','unavailable','rejected'].includes(error?.code)?error.code:'rejected';return {code,message:code==='unknown'?'Editor outcome unknown. Retain the draft and inspect current state.':'Editor operation unavailable or rejected.'};}

/** Wrap an existing reviewed editor adapter and its existing sole-writer read.
 * Own only native lifecycle tickets and per-view HTTP listeners; never open a store. */
export function createEditorHostEndpoint({editor,generation,readDocument}){
  identifier(generation,'generation');
  if(!editor||typeof readDocument!=='function')throw new HostError('unavailable','Existing editor authority is required.');
  const views=new Map();let closed=false,closing;
  function current(actual){source(actual,generation);const view=views.get(actual.viewId);if(closed||!view||view.closing||view.epoch!==actual.navigationEpoch)throw new HostError('denied','Native editor view is revoked.');editor.lifecycleState(actual);return view;}
  function revoke(viewId){
    const view=views.get(viewId);if(!view)return Promise.resolve({revoked:true});
    // Keep the owner visible to duplicate revokes and endpoint shutdown until
    // the server has drained its admitted handlers, including destroyed sockets.
    if(view.closing)return view.closing;
    return view.closing=Promise.resolve().then(async()=>{
      const results=await Promise.allSettled([Promise.resolve().then(()=>editor.revokeView(viewId)),Promise.resolve().then(()=>view.server?.close())]);if(results.some(result=>result.status==='rejected'))throw new HostError('unknown','Editor context or asset owner did not confirm close.');
      if(views.get(viewId)===view)views.delete(viewId);
      return {revoked:true};
    });
  }
  async function register(p){
    if(closed||views.has(p.viewId)||views.size>=8)throw new HostError('denied','Native editor view unavailable.');
    const view={epoch:p.navigationEpoch,server:null,flushes:new Map()};views.set(p.viewId,view);
    try{
      const document=await readDocument(p.itemId);
      if(views.get(p.viewId)!==view||view.closing||closed)throw new HostError('stale','Native editor registration revoked.');
      if(document?.id!==p.itemId||!['design','image','slides','document','video','motion'].includes(document.kind))throw new HostError('unavailable','This item has no trusted editor.');
      const grant=editor.registerView({...p,kind:document.kind}),actual={generation,viewId:p.viewId,navigationEpoch:p.navigationEpoch,url:EDITOR_DOCUMENT_URL,topFrame:true};
      view.itemId=p.itemId;view.kind=document.kind;
      const server=await createWorkAssetServer({editor,source:actual});view.server=server;
      if(views.get(p.viewId)!==view||view.closing||closed){await server.close();throw new HostError('stale','Native editor registration revoked.');}
      return {binding:{...grant,kind:document.kind},assetTransport:server.nativeHeaderGrant(),contentSecurityPolicy:server.contentSecurityPolicy()};
    }catch(error){if(views.get(p.viewId)===view)await revoke(p.viewId);throw error;}
  }
  async function request(value){
    validateEditorEnvelope(value,generation);if(closed)throw new HostError('denied','Editor host closed.');
    const p=value.params;
    if(value.method==='register')return register(p);
    if(value.method==='revoke')return revoke(p.viewId);
    if(value.method==='shutdownState')return editor.shutdownState();
    const view=current(p.source);
    if(value.method==='dispatch'){
      const reply=await editor.request(p.source,JSON.stringify(p.request));current(p.source);
      if(p.request.method==='editor.context.prepareBrand')return {reply:{...reply,previewAssets:reply.assets.map(asset=>({assetId:asset.id,url:view.server.assetUrl({itemId:view.itemId,assetId:asset.id,hash:asset.hash})}))}};
      return {reply};
    }
    if(value.method==='lifecycle')return editor.lifecycleState(p.source);
    if(value.method==='flushBegin'){
      // Keep the original completion even after expiry. An idle lifecycle or a
      // later valid receipt must never turn an expired native close into success.
      if(view.flushes.size>=8)throw new HostError('unknown','Native close receipts exhausted.');
      const ticket=editor.requestFlush(p.source,{timeoutMs:p.timeoutMs});view.flushes.set(ticket.flushId,ticket.completion);return {flushId:ticket.flushId};
    }
    if(value.method==='flushAwait'){const completion=view.flushes.get(p.flushId);if(!completion)throw new HostError('denied','Unknown native flush ticket.');return completion;}
    if(value.method==='assets'){
      const document=await readDocument(view.itemId);current(p.source);
      if(document.revision!==p.documentRevision)throw new HostError('stale','Asset document revision changed.');
      if(document.assets.length>256)throw new HostError('unavailable','Asset mapping exceeds the trusted editor limit.');
      const assets=document.assets.map(asset=>({assetId:asset.id,url:view.server.assetUrl({itemId:view.itemId,assetId:asset.id,...(asset.hash?{hash:asset.hash}:{})})}));
      return {type:'editor.assets',generation,viewId:p.source.viewId,navigationEpoch:p.source.navigationEpoch,itemId:view.itemId,documentRevision:p.documentRevision,assets};
    }
    reject();
  }
  return {request,shutdownState:()=>editor.shutdownState(),close(){
    if(closing)return closing;
    // Refuse before destroying current view authority. The caller can still save
    // or cancel staged edits after a blocked normal shutdown; there is no force bypass.
    if(editor.shutdownState().blocked)return Promise.reject(new HostError('unknown','Host shutdown is blocked by retained or incomplete editor drafts.'));
    closed=true;return closing=(async()=>{await Promise.all([...views.keys()].map(revoke));await editor.close();})();
  }};
}
