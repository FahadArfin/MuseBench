import {EDITOR_CONTEXT_METHODS,validateEditorContext} from './native-editor-context-protocol.mjs';
import {validateWorkRequest,workFault} from './native-work-protocol.mjs';
import {WORK_LIMITS} from './work-limits.mjs';

export const EDITOR_DOCUMENT_URL='https://musebench-editor.localhost/index.html';
export const EDITOR_FRAME_BYTES=1024*1024;
export const EDITOR_WORK_METHODS=Object.freeze(['work.document.read','work.document.readChunk','work.document.commit','work.document.transfer.begin','work.document.transfer.chunk','work.document.transfer.commit','work.document.transfer.cancel','work.item.command','work.assets.command','work.jobs.command']);
export const EDITOR_DRAFT_METHODS=Object.freeze(['editor.draft.begin','editor.draft.chunk','editor.draft.finish','editor.draft.cancel','editor.draft.list','editor.draft.readChunk']);
export const EDITOR_DRAFT_BYTES=8*1024*1024;
export const EDITOR_LIFECYCLE_METHODS=Object.freeze(['editor.dirty.changed','editor.selection.changed','editor.flush.completed',...EDITOR_DRAFT_METHODS]);
export const EDITOR_METHODS=Object.freeze([...EDITOR_WORK_METHODS,...EDITOR_LIFECYCLE_METHODS,...EDITOR_CONTEXT_METHODS]);
export const EDITOR_COMMANDS=Object.freeze(['versions','checkpoint','restore','sources','mediaDerivative','mediaDerivatives','propose','proposals','applyProposal','discardProposal','stopProposal','assets','exportCapabilities','export','present','presenterSlide','closePresenter']);
// Never permit remote execution, frames, workers or arbitrary file/resource URLs.
export const EDITOR_CSP="default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' musebench-work-asset: blob:; media-src musebench-work-asset: blob:; connect-src 'none'; frame-src 'none'; worker-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
const fields=['generation','viewId','navigationEpoch','itemId','token','requestId','method','params'];
const identity=value=>typeof value==='string'&&/^[A-Za-z0-9_-]{1,128}$/.test(value);
// Source document IDs follow work-documents.mjs's private id validator, not pipe IDs.
export const isEditorWorkId=value=>typeof value==='string'&&!!value.trim()&&value.length<=WORK_LIMITS.maxIdLength&&/^[\p{L}\p{N}_:. -]+$/u.test(value);
const natural=value=>Number.isSafeInteger(value)&&value>=0;
export function validateEditorLifecycle(method,params){
  if(EDITOR_DRAFT_METHODS.includes(method))return validateEditorDraft(method,params);
  const fields={'editor.dirty.changed':['editSequence','dirty'],'editor.selection.changed':['editSequence','surfaceId','nodeIds'],'editor.flush.completed':['flushId','editSequence','revision']}[method];
  if(!fields||!params||Array.isArray(params)||Object.keys(params).length!==fields.length||Object.keys(params).some(key=>!fields.includes(key))||!natural(params.editSequence))throw workFault('rejected','Invalid editor lifecycle fields.');
  if(method==='editor.dirty.changed'&&typeof params.dirty!=='boolean')throw workFault('rejected','Invalid dirty state.');
  if(method==='editor.selection.changed'&&((params.surfaceId!==null&&!isEditorWorkId(params.surfaceId))||!Array.isArray(params.nodeIds)||params.nodeIds.length>WORK_LIMITS.maxNodesPerSurface||params.nodeIds.some(id=>!isEditorWorkId(id))||new Set(params.nodeIds).size!==params.nodeIds.length||params.surfaceId===null&&params.nodeIds.length))throw workFault('rejected','Invalid editor selection.');
  if(method==='editor.flush.completed'&&(!identity(params.flushId)||!natural(params.revision)))throw workFault('rejected','Invalid flush receipt.');
  return params;
}

export function validateEditorDraft(method,p){
  const fields={'editor.draft.begin':['kind','baseRevision','editSequence','totalBytes','sha256'],'editor.draft.chunk':['handle','cursor','text'],'editor.draft.finish':['handle'],'editor.draft.cancel':['handle'],'editor.draft.list':['kind'],'editor.draft.readChunk':['draftId','cursor']}[method];
  if(!fields||!p||typeof p!=='object'||Array.isArray(p)||Object.keys(p).length!==fields.length||Object.keys(p).some(k=>!fields.includes(k)))throw workFault('rejected','Invalid editor draft fields.');
  if('kind'in p&&!['design','image','slides','document','video','motion'].includes(p.kind)||'handle'in p&&!identity(p.handle)||'draftId'in p&&!identity(p.draftId)||'cursor'in p&&!natural(p.cursor))throw workFault('rejected','Invalid editor draft scope.');
  if(method==='editor.draft.begin'&&(!natural(p.baseRevision)||!natural(p.editSequence)||p.editSequence<1||!natural(p.totalBytes)||p.totalBytes<1||p.totalBytes>EDITOR_DRAFT_BYTES||typeof p.sha256!=='string'||!/^[a-f0-9]{64}$/.test(p.sha256)))throw workFault('rejected','Editor draft exceeds its capacity budget.');
  if(method==='editor.draft.chunk'&&(typeof p.text!=='string'||!p.text||Buffer.byteLength(p.text)>64*1024||Buffer.from(p.text).toString('utf8')!==p.text))throw workFault('rejected','Invalid editor draft UTF-8 chunk.');
  return p;
}

export function parseEditorRequest(raw) {
  if(typeof raw!=='string'||Buffer.byteLength(raw)>EDITOR_FRAME_BYTES)throw workFault('rejected','Editor frame exceeds its budget.');
  let request;try{request=JSON.parse(raw);}catch{throw workFault('rejected','Invalid editor JSON.');}
  if(!request||Array.isArray(request)||typeof request!=='object'||Object.keys(request).length!==fields.length||Object.keys(request).some(key=>!fields.includes(key))
    ||!['generation','viewId','requestId'].every(key=>identity(request[key]))||!isEditorWorkId(request.itemId)||!Number.isSafeInteger(request.navigationEpoch)||request.navigationEpoch<1
    ||typeof request.token!=='string'||!/^[A-Za-z0-9_-]{43}$/.test(request.token))throw workFault('rejected','Invalid editor envelope.');
  if(!EDITOR_METHODS.includes(request.method)||request.params?.type&&!EDITOR_COMMANDS.includes(request.params.type))throw workFault('denied','Editor method is not permitted.');
  if(EDITOR_CONTEXT_METHODS.includes(request.method))validateEditorContext(request.method,request.params);else if(EDITOR_LIFECYCLE_METHODS.includes(request.method))validateEditorLifecycle(request.method,request.params);else validateWorkRequest(request.method,request.params);
  if(request.method==='work.document.transfer.chunk'&&(typeof request.params.text!=='string'||Buffer.byteLength(request.params.text)>64*1024))throw workFault('rejected','Editor chunk exceeds its budget.');
  return request;
}

export function validateEditorGrant({viewId,navigationEpoch,itemId,methods,commands}) {
  if(!identity(viewId)||!isEditorWorkId(itemId)||!Number.isSafeInteger(navigationEpoch)||navigationEpoch<1
    ||!Array.isArray(methods)||methods.some(method=>!EDITOR_METHODS.includes(method))
    ||!Array.isArray(commands)||commands.some(command=>!EDITOR_COMMANDS.includes(command)))throw workFault('denied','Invalid editor grant.');
}
