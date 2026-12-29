import {validateMeasurementRunPlan} from './continuation-measurement-contract2.mjs';
import {randomUUID} from 'node:crypto';
import {validateNativeCall,NATIVE_TOOLS} from '../shared/native-control.mjs';

class NativeControlError extends Error {}
const failure=message=>new NativeControlError(message);
const opaqueFailure=error=>error instanceof NativeControlError?error:failure('Native service request failed. Inspect the current state before continuing.');
const RESULT_LIMIT=4*1024*1024, CHUNK_LIMIT=64*1024;
const clean=(v,max=240)=>typeof v==='string'?v.replace(/[\x00-\x1f\x7f]/g,' ').slice(0,max):'';
const id=v=>typeof v==='string'&&/^[A-Za-z0-9_.:-]{1,128}$/.test(v);
const revision=v=>Number.isSafeInteger(v)&&v>=0;
const textResult=value=>({content:[{type:'text',text:JSON.stringify(value)}]});
const bounded=result=>{if(Buffer.byteLength(JSON.stringify(result))>RESULT_LIMIT)throw failure('Native result too large.');return result;};
const flag=v=>v===true;
const stateText=v=>v===null||v===undefined?null:clean(String(v),16);
const bounds=v=>Object.fromEntries(['x','y','width','height'].map(k=>[k,Number.isFinite(v?.[k])?Math.round(v[k]):0]));
function workspaceInputActions(plan, measurementFixture) {
 if (plan === undefined) return null;
 if (!measurementFixture || plan.target !== 'native' || plan.profileId !== 'work-finance-active120' ||
     plan.kind !== 'interactive' || plan.durationMs !== 120000 || plan.selection.measurementProfile !== 'full120s') {
  throw failure('Invalid workspace input plan.');
 }
 validateMeasurementRunPlan(plan);
 const actions = new Map([['startup', {kind:'code-startup', text:'Continuation startup 🧭'}]]);
 for (const action of plan.actions) {
  if (action.operation === 'library-query' || action.operation === 'finance-query') {
   actions.set(action.id, {kind:action.operation, text:action.value});
  }
 }
 return actions;
}
function measurementProjection(value, workspaceInputs){
 const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
 const text=(v,max)=>typeof v==='string'&&v.length>0&&Buffer.byteLength(v,'utf8')<=max&&!/[\x00-\x1f\x7f]/.test(v);
 const positive=v=>Number.isSafeInteger(v)&&v>0;
 const out={};
 if(value.measurementFocus!==undefined){
  const focus=value.measurementFocus;
  const draft=focus?.kind==='draft-focus';
  const keys=['kind','accessibilityId','viewId','sourceId','epoch'];
  if(draft)keys.push('actionId');
  if(!exact(focus,keys)||(!draft&&focus.kind!=='startup-focus')||(draft&&!id(focus.actionId))||
     focus.accessibilityId!=='code.chat.composer'||!text(focus.viewId,160)||!text(focus.sourceId,160)||!positive(focus.epoch)){
   throw failure('Invalid fixture focus instruction.');
  }
  out.measurementFocus={kind:focus.kind,accessibilityId:focus.accessibilityId,viewId:focus.viewId,sourceId:focus.sourceId,epoch:focus.epoch,...(draft?{actionId:focus.actionId}:{})};
 }
 if(value.measurementInput!==undefined){const i=value.measurementInput,keys=['kind','actionId','viewId','viewEpoch','sourceId','baselineRevision','inputSerial','layoutEpoch','text'];
  const action=workspaceInputs?.get(i?.actionId);
  const allowed=workspaceInputs ? action!==undefined && action.kind===i.kind && action.text===i.text : ['code-startup','code-draft'].includes(i?.kind);
  if(!exact(i,keys)||!allowed||!text(i.actionId,160)||!text(i.viewId,160)||!text(i.sourceId,160)||!positive(i.viewEpoch)||!revision(i.baselineRevision)||!positive(i.inputSerial)||!positive(i.layoutEpoch)||!text(i.text,1024))throw failure('Invalid fixture input instruction.');
  out.measurementInput={kind:i.kind,actionId:i.actionId,viewId:i.viewId,viewEpoch:i.viewEpoch,sourceId:i.sourceId,baselineRevision:i.baselineRevision,inputSerial:i.inputSerial,layoutEpoch:i.layoutEpoch,text:i.text};
 }
 return out;
}
function inspect(value,measurementFixture,workspaceInputs){
 if(!value||!Array.isArray(value.headings)||!Array.isArray(value.controls))throw failure('Invalid native UI reply.');
 return {source:'MuseBench shell; embedded provider pages excluded',viewport:{width:bounds(value.viewport).width,height:bounds(value.viewport).height},theme:clean(value.theme,40),headings:value.headings.slice(0,40).map(v=>clean(v,160)),controls:value.controls.filter(c=>c.visible!==false&&c.browserBoundary!==true).slice(0,160).map(c=>({role:clean(c.role,40),label:clean(c.label,160),disabled:flag(c.disabled),expanded:stateText(c.expanded),selected:stateText(c.selected),bounds:bounds(c.bounds)})),...(value.navigation?{navigation:{committed:flag(value.navigation.committed),visualSettled:flag(value.navigation.visualSettled)}}:{}),...(measurementFixture?measurementProjection(value,workspaceInputs):{})};
}
const engine=v=>v?{engine:{enabled:flag(v.enabled),running:flag(v.running),windowOpen:flag(v.windowOpen),trayAvailable:flag(v.trayAvailable)}}:{};
function projectStatus(v){
 const runtime=v?.runtime??{},personal=v?.personal??{},chats=Array.isArray(v?.chats)?v.chats:[];
 return {...engine(v?.engine),version:clean(v?.version,80),platform:clean(v?.platform,20),arch:clean(v?.arch,20),packaged:flag(v?.packaged),busy:flag(v?.busy),selectedTaskId:v?.selectedTaskId?clean(v.selectedTaskId,160):null,runtime:{status:clean(runtime.status,80),hostVersion:runtime.hostVersion?clean(runtime.hostVersion,80):null,liveVerified:flag(runtime.liveVerified),needsAttention:flag(runtime.needsAttention)},personal:{destination:clean(personal.destination,80),loading:flag(personal.loading),visible:flag(personal.visible),authenticating:flag(personal.authenticating),hasError:flag(personal.hasError),available:flag(personal.available)},chats:chats.slice(0,100).map(c=>({id:clean(c.id,160),title:clean(c.title),projectId:c.projectId?clean(c.projectId,160):null,status:clean(c.status,80),archived:flag(c.archived)})),chatsTruncated:flag(v?.chatsTruncated)||chats.length>100};
}
function diagnostics(v){
  const phases=['dispatched','claimed','committed','visual-settled','visual-unsettled','replied'];
 const pick=(v,allowed,fallback)=>allowed.includes(v)?v:fallback;
 const elapsed=v=>Number.isFinite(v)?Math.max(0,Math.min(1_000_000,Math.round(v))):0;
 const operations=(Array.isArray(v?.operations)?v.operations:[]).slice(-20).map(o=>({operation:pick(o.operation,['inspect_ui','navigate'],'unknown'),target:pick(o.target,NATIVE_TOOLS.find(t=>t.name==='navigate').inputSchema.properties.target.enum,'none'),phase:pick(o.phase,phases,'dispatched'),outcome:pick(o.outcome,['pending','completed','expired','cancelled','renderer-lost','failed','unknown'],'unknown'),elapsedMs:elapsed(o.elapsedMs),phases:(Array.isArray(o.phases)?o.phases:[]).slice(0,20).map(p=>({phase:pick(p.phase,phases,'dispatched'),elapsedMs:elapsed(p.elapsedMs)}))}));
 const kinds=new Set(['renderer-console-error','renderer-process-gone','renderer-unresponsive','renderer-responsive']);
 return {...engine(v?.engine),operations,responsive:v?.responsive===null?null:flag(v?.responsive),visible:flag(v?.visible),minimized:flag(v?.minimized),controllerHasError:flag(v?.controllerHasError),events:(Array.isArray(v?.events)?v.events:[]).filter(e=>kinds.has(e.kind)).slice(-50).map(e=>({kind:e.kind,at:clean(e.at,40)}))};
}

/** Authenticated host delegate only. Never give this capability to retained/remote views.
 * lifecycle.snapshot() supplies the live owner's {blocked,windowGeneration,revision}.
 * semanticClient.call accepts only the four existing UI operations. Capture chunk
 * and release capabilities are private and bound to the same request/window owner.
 * No endpoint, grant, filesystem access, or process spawning is implemented here.
 */
export function createNativeControlAdapter(options){
 let semanticClient,lifecycle,readChat,status,measurementFixture,workspaceInputs;
 try{({semanticClient,lifecycle,readChat,status,measurementFixture=false}=options);
 if(typeof measurementFixture!=='boolean')throw failure('Invalid fixture mode.');
 workspaceInputs=workspaceInputActions(options.workspaceInputPlan,measurementFixture);
 if(typeof lifecycle?.snapshot!=='function'||typeof semanticClient?.call!=='function'||typeof readChat!=='function'||typeof status!=='function')throw failure('Native control dependencies unavailable.');
 }catch(error){throw opaqueFailure(error);}
 let closed=false,closing;const active=new Set();
 const live=()=>{if(closed)throw failure('Native control is closed.');const s=lifecycle.snapshot();if(s?.blocked!==false)throw failure('MuseBench is starting, closing or updating. Try again when it is ready.');if(!id(s.windowGeneration)||!revision(s.revision))throw failure('Native window generation unavailable.');return {...s};};
 return Object.freeze({
  async call(name,args,options={}){
   try{
   const {signal}=options;
   validateNativeCall(name,args);args=structuredClone(args);validateNativeCall(name,args);
   const owner=live();
   if(name==='screenshot'&&(typeof semanticClient.readCaptureChunk!=='function'||typeof semanticClient.releaseCapture!=='function'))throw failure('Native capture capability unavailable.');
   if(signal?.aborted)throw failure('Native request cancelled.');if(active.size>=4)throw failure('App control is busy.');
   const abort=new AbortController(),requestId=randomUUID(),deadlineMs=Date.now()+(name==='screenshot'?6000:8000);
   const cancel=()=>abort.abort();signal?.addEventListener('abort',cancel,{once:true});
   const guard=()=>{if(abort.signal.aborted)throw failure('Native request cancelled. Inspect the current state before continuing.');if(Date.now()>=deadlineMs)throw failure('Native request expired. Inspect the current state before continuing.');if(live().windowGeneration!==owner.windowGeneration)throw failure('Native window generation changed.');};
   let timer,onAbort;const entry={abort};active.add(entry);
   const work=Promise.resolve().then(async()=>{
    guard();
    if(name==='app_status'){const v=await status();guard();return bounded(textResult(projectStatus(v)));}
    if(name==='read_chat'){
     const limit=args.limit??20,page=await readChat({...args,limit});guard();
     if(!page||!Array.isArray(page.messages))throw failure('Invalid history reply.');
     return bounded(textResult({taskId:args.taskId,before:page.before?clean(page.before,200):null,total:Number.isSafeInteger(page.total)&&page.total>=0?page.total:0,messages:page.messages.slice(0,limit).map(m=>({id:clean(m.id,200),role:clean(m.role,40),text:clean(m.text,3000),truncated:(m.textLength??m.text?.length??0)>3000,at:clean(m.at,100)}))}));
    }
    const request={requestId,windowGeneration:owner.windowGeneration,expectedRevision:owner.revision,deadlineMs,operation:name,args};
    const reply=await semanticClient.call(request,{signal:abort.signal});
    // Release even malformed/stale/late capture replies using the admitted owner.
    const handle=name==='screenshot'&&id(reply?.value?.handle)?reply.value.handle:null;
    try{
     guard();if(reply?.requestId!==requestId||reply.windowGeneration!==owner.windowGeneration||!revision(reply.revision)||reply.revision<owner.revision)throw failure('Native reply identity or revision expired.');
     if(name!=='screenshot')return bounded(textResult(name==='diagnostics'?diagnostics(reply.value):inspect(reply.value,measurementFixture,workspaceInputs)));
     const capture=reply.value;
     if(!handle||!['image/png','image/jpeg'].includes(capture.mimeType)||!Number.isSafeInteger(capture.byteLength)||capture.byteLength<1||4*Math.ceil(capture.byteLength/3)+100>RESULT_LIMIT||typeof semanticClient.readCaptureChunk!=='function'||typeof semanticClient.releaseCapture!=='function')throw failure('Invalid or oversized native capture.');
     const parts=[];let offset=0;
     while(offset<capture.byteLength){
      guard();const chunk=await semanticClient.readCaptureChunk({requestId,windowGeneration:owner.windowGeneration,handle,offset,maxBytes:CHUNK_LIMIT},{signal:abort.signal});guard();
      if(chunk?.requestId!==requestId||chunk.windowGeneration!==owner.windowGeneration||chunk.handle!==handle||chunk.offset!==offset||typeof chunk.data!=='string'||chunk.data.length>4*Math.ceil(CHUNK_LIMIT/3)||!/^([A-Za-z0-9+/]{4})*([A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(chunk.data))throw failure('Invalid native capture chunk.');
      const part=Buffer.from(chunk.data,'base64');if(!part.length||part.length>CHUNK_LIMIT||part.toString('base64')!==chunk.data||offset+part.length>capture.byteLength||chunk.done!==(offset+part.length===capture.byteLength))throw failure('Invalid native capture bounds.');
      parts.push(part);offset+=part.length;
     }
     guard();return bounded({content:[{type:'image',mimeType:capture.mimeType,data:Buffer.concat(parts).toString('base64')}]});
    }finally{if(handle)await semanticClient.releaseCapture?.({requestId,windowGeneration:owner.windowGeneration,handle});}
   });
   // Capacity is held until underlying native work settles, including cancellation.
   const terminal=work.catch(error=>{throw opaqueFailure(error);}).finally(()=>active.delete(entry));
   try{return await Promise.race([terminal,new Promise((_,reject)=>{onAbort=()=>reject(failure('Native request cancelled. Inspect the current state before continuing.'));abort.signal.addEventListener('abort',onAbort,{once:true});timer=setTimeout(()=>abort.abort(),Math.max(0,deadlineMs-Date.now()));if(abort.signal.aborted)onAbort();})]);}
   finally{clearTimeout(timer);signal?.removeEventListener('abort',cancel);abort.signal.removeEventListener('abort',onAbort);}
   }catch(error){throw opaqueFailure(error);}
  },
  close(){if(closing)return closing;closed=true;for(const e of active)e.abort.abort();closing=Promise.resolve().then(()=>semanticClient.close?.());return closing;}
 });
}
