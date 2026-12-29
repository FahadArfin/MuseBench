// Host-private reverse transport. This is not an endpoint or an authentication grant.
import {randomUUID} from 'node:crypto';
import {encodeFrame} from '../shared/native-host-protocol.mjs';
import {validateNativeCall} from '../shared/native-control.mjs';

const CALL='appControl.semantic.call',READ='appControl.capture.readChunk',RELEASE='appControl.capture.release';
const METHODS=new Set([CALL,READ,RELEASE]);
const OPERATIONS=new Set(['inspect_ui','navigate','screenshot','diagnostics']);
const ERROR_CODES=new Set(['busy','closed','closing','expired','unknown','renderer-lost','window-unavailable','failed','invalid-request','stale-generation','duplicate-request','capture-busy','capture-unavailable','capture-owner','capture-bounds','capture-window-unavailable','capture-failed','capture-unsupported','capture-window-changed','capture-encoding-failed','capture-platform-unavailable','unsupported-target','cancelled','unavailable']);
const id=value=>typeof value==='string'&&/^[A-Za-z0-9_.:-]{1,128}$/.test(value);
const integer=value=>Number.isSafeInteger(value)&&value>=0;
const object=value=>value!==null&&typeof value==='object'&&!Array.isArray(value);
function exact(value,fields){return object(value)&&Object.keys(value).length===fields.length&&fields.every(field=>Object.hasOwn(value,field));}
function requireValid(condition){if(!condition)throw new Error('Invalid native semantic frame.');}
function failure(code='unknown'){
 const error=new Error(code==='busy'?'Native semantic transport is busy.':code==='unknown'?'Native operation outcome is unknown. Inspect the current state before continuing.':'Native semantic request rejected.');
 error.name='NativeSemanticTransportError';error.code=code;return error;
}
function owner(value,generation){return id(value.requestId)&&value.windowGeneration===generation&&id(value.handle);}
function validateParams(method,value,generation,state){
 if(method===CALL){
  requireValid(exact(value,['requestId','windowGeneration','expectedRevision','deadlineMs','operation','args']));
  requireValid(id(value.requestId)&&value.windowGeneration===generation&&integer(value.expectedRevision)&&value.expectedRevision===state.revision&&integer(value.deadlineMs)&&value.deadlineMs>0&&OPERATIONS.has(value.operation));
  validateNativeCall(value.operation,value.args);
  value.deadlineMs-=100;
  requireValid(value.deadlineMs>Date.now());
 }else if(method===READ){
  requireValid(exact(value,['requestId','windowGeneration','handle','offset','maxBytes'])&&owner(value,generation));
  requireValid(integer(value.offset)&&value.offset<4*1024*1024&&integer(value.maxBytes)&&value.maxBytes>0&&value.maxBytes<=65536);
 }else{
  requireValid(method===RELEASE&&exact(value,['requestId','windowGeneration','handle'])&&owner(value,generation));
 }
}
function validateResult(method,value,params,generation){
 if(method===CALL){
  requireValid(exact(value,['requestId','windowGeneration','revision','value']));
  requireValid(value.requestId===params.requestId&&value.windowGeneration===generation&&integer(value.revision)&&value.revision>=params.expectedRevision&&object(value.value));
  if(params.operation==='screenshot'){
   const image=value.value;
   requireValid(exact(image,['handle','mimeType','byteLength'])&&id(image.handle)&&['image/png','image/jpeg'].includes(image.mimeType)&&integer(image.byteLength)&&image.byteLength>0&&4*Math.ceil(image.byteLength/3)+100<=4*1024*1024);
  }
 }else if(method===READ){
  requireValid(exact(value,['requestId','windowGeneration','handle','offset','data','done']));
  requireValid(value.requestId===params.requestId&&value.windowGeneration===generation&&value.handle===params.handle&&value.offset===params.offset&&typeof value.done==='boolean');
  requireValid(typeof value.data==='string'&&value.data.length>0&&value.data.length<=4*Math.ceil(params.maxBytes/3)&&/^([A-Za-z0-9+/]{4})*([A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(value.data));
  const bytes=Buffer.from(value.data,'base64');
  requireValid(bytes.length>0&&bytes.length<=params.maxBytes&&bytes.length<=65536&&bytes.toString('base64')===value.data&&params.offset+bytes.length<=4*1024*1024);
 }else{
  requireValid(exact(value,['released'])&&value.released===true);
 }
}

/**
 * send(frame) synchronously enqueues or throws/returns false. budget reserves the
 * encoded frame's bytes and one slot in the parent's shared process budget.
 * A caller abort after enqueue does not settle native work: the outer authenticated
 * adapter owns caller deadlines, while this leaf retains capacity for late replies.
 */
export function createNativeSemanticTransport(options){
 let generation,send,onFatal,budget;
 try{
  ({generation,send,onFatal=()=>{},budget={tryAcquire:()=>true,release:()=>{}}}=options);
  requireValid(id(generation)&&typeof send==='function'&&typeof onFatal==='function'&&typeof budget.tryAcquire==='function'&&typeof budget.release==='function');
 }catch{throw failure('unavailable');}
 let closed=false,fatalReported=false;
 let state={windowGeneration:generation,revision:0,blocked:true};
 const pending=new Map(),terminal=new Set();
 function remember(requestId){
  terminal.add(requestId);
  if(terminal.size>100_000)terminal.delete(terminal.values().next().value);
 }
 function close(){
  if(closed)return;
  closed=true;state={...state,blocked:true};
  for(const [requestId,entry] of pending){
   pending.delete(requestId);remember(requestId);entry.reject(failure('unknown'));
   try{budget.release(entry.bytes);}catch{ /* Terminal owner must not admit replacements. */ }
  }
 }
 function fatal(stage='native-semantic'){
  if(fatalReported)return;
  fatalReported=true;close();
  try{onFatal(failure('protocol-error'),stage);}catch{ /* Never export callback details. */ }
 }
 function finish(requestId,entry,error,value){
  if(!pending.delete(requestId))return;
  remember(requestId);
  try{budget.release(entry.bytes);}catch{entry.reject(failure('unknown'));fatal();return;}
  if(error)entry.reject(error);else entry.resolve(value);
 }
 async function dispatch(method,rawParams,options={}){
  if(closed)throw failure('closed');
  if(state.blocked&&method!==RELEASE)throw failure('unavailable');
  let params;
  try{
   requireValid(METHODS.has(method));
   params=structuredClone(rawParams);validateParams(method,params,generation,state);
   if(options.signal?.aborted)throw failure('cancelled');
  }catch{throw failure('invalid-request');}
  if(pending.size>=4)throw failure('busy');
  let requestId;
  do{requestId=randomUUID();}while(pending.has(requestId)||terminal.has(requestId));
  const frame={protocol:2,generation,kind:'semantic.request',requestId,method,params};
  let bytes;
  try{bytes=encodeFrame(frame).length;}catch{throw failure('invalid-request');}
  let admitted=false;
  try{admitted=budget.tryAcquire(bytes)===true;}catch{throw failure('unavailable');}
  if(!admitted)throw failure('busy');
  return new Promise((resolve,reject)=>{
   const entry={method,params,bytes,resolve,reject};pending.set(requestId,entry);
   try{
    const accepted=send(frame);
    if(accepted===false)throw failure('unavailable');
    if(accepted&&typeof accepted.then==='function'){fatal();return;}
   }catch{finish(requestId,entry,failure('unavailable'));}
  });
 }
 function accept(rawFrame){
  if(closed)return false;
  let stage='semantic-envelope';
  try{
   // Reuse the existing 1-MiB encoder bound even for direct in-process callers.
   encodeFrame(rawFrame);
   const frame=structuredClone(rawFrame);
   requireValid(frame.protocol===2&&frame.generation===generation);
   if(frame.kind==='semantic.state'){
    stage='semantic-state';
    requireValid(exact(frame,['protocol','generation','kind','state']));
    requireValid(exact(frame.state,['windowGeneration','revision','blocked'])&&frame.state.windowGeneration===generation&&integer(frame.state.revision)&&frame.state.revision>=state.revision&&typeof frame.state.blocked==='boolean');
    state={...frame.state};return true;
   }
   requireValid(frame.kind==='semantic.response'&&id(frame.requestId)&&METHODS.has(frame.method));
   const hasResult=Object.hasOwn(frame,'result');
   requireValid(exact(frame,['protocol','generation','kind','requestId','method',hasResult?'result':'error']));
   const entry=pending.get(frame.requestId);
   stage='semantic-reply-owner';
   requireValid(entry&&entry.method===frame.method);
   if(hasResult){
    stage='semantic-result';
    validateResult(frame.method,frame.result,entry.params,generation);
    finish(frame.requestId,entry,null,frame.result);
   }else{
    stage='semantic-error-code';
    requireValid(exact(frame.error,['code'])&&ERROR_CODES.has(frame.error.code));
    finish(frame.requestId,entry,failure(frame.error.code));
   }
   return true;
  }catch{fatal(stage);return false;}
 }
 const semanticClient=Object.freeze({
  call:(params,options)=>dispatch(CALL,params,options),
  readCaptureChunk:(params,options)=>dispatch(READ,params,options),
  releaseCapture:(params,options)=>dispatch(RELEASE,params,options),
  close,
 });
 return Object.freeze({semanticClient,lifecycle:Object.freeze({snapshot:()=>({...state,blocked:closed||state.blocked})}),accept,close});
}
