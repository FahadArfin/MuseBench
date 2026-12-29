// This object exists only in the inherited protocol-2 host. Remote documents
// have no reference to it. Source Personal remains the sole domain coordinator.
import {createPersonalServiceAdapter} from './personal-service-adapter.mjs';
import {encodeFrame} from '../shared/native-host-protocol.mjs';
import {validatePersonalCommand} from '../../electron/personal-policy.mjs';
const identity=x=>typeof x==='string'&&/^[A-Za-z0-9_-]{1,128}$/.test(x);
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
const fail=code=>Object.assign(Error(`Personal ${code}`),{code});
export function validatePersonalEnvelope(frame,generation){
 if(!exact(frame,['protocol','generation','kind','domain','requestId','method','params'])||frame.protocol!==2||frame.generation!==generation||frame.kind!=='personal.native.request'||frame.domain!=='personal'||!/^personal-[0-9]+-[0-9]+$/.test(frame.requestId))throw fail('denied');
 const p=frame.params;
 if(frame.method==='command'){if(!exact(p,['context','input']))throw fail('denied');validatePersonalCommand(p.input);}
 else if(frame.method==='occlusion'){if(!exact(p,['value'])||typeof p.value!=='boolean')throw fail('denied');}
 else if(!['snapshot','flush','stop','close','status','fixture'].includes(frame.method)||!exact(p,[]))throw fail('denied');
 return frame;
}
export function createPersonalHostEndpoint({generation,windowId,send,budget,metaPinStore,fixture,namespace='0',onFatal=()=>{}}={}){
 if(!identity(namespace)||!identity(generation)||!identity(windowId)||typeof send!=='function'||typeof budget?.tryAcquire!=='function'||typeof budget?.release!=='function')throw fail('unavailable');
 const pending=new Map(),views=new Map();let serial=0,closed=false,unknown=false,closing;let phaseQueue=Promise.resolve();
 const phaseDispatch=(method,params)=>{const next=dispatch(method,params,phaseQueue);phaseQueue=next.catch(()=>{});return next;};
 function dispatch(method,params,after=Promise.resolve()){
  if(closed||unknown&&method!=='close')return Promise.reject(fail('unknown'));
  const requestId=`personal-view-${namespace}-${++serial}`,frame={protocol:2,generation,kind:'personal.view.request',requestId,method,params};
  const bytes=encodeFrame(frame).length;if(!budget.tryAcquire(bytes))return Promise.reject(fail('busy'));
  return new Promise((resolve,reject)=>{pending.set(requestId,{method,bytes,resolve,reject});void after.then(()=>{if(!pending.has(requestId))return;try{if(send(frame)===false)throw fail('unavailable');}catch(error){pending.delete(requestId);budget.release(bytes);reject(error);}});});
 }
 const service=createPersonalServiceAdapter({views:{generation,windowId,metaPinStore,
  openExternal:()=>{throw fail('unavailable');},
  accountGenerationChanged:value=>{void dispatch('accountGeneration',value).catch(()=>{unknown=true;});},
  async create({callbacks,...spec}){
   const entry={spec,callbacks,url:spec.url,epoch:0,loading:false,destroyed:false,tickets:new Map(),listeners:new Map()};views.set(spec.id,entry);
   try{await dispatch('create',spec);}catch(error){entry.destroyed=true;views.delete(spec.id);throw error;}
   return {contents:{getURL:()=>entry.url,isDestroyed:()=>entry.destroyed,isLoadingMainFrame:()=>entry.loading,
    runPersonalOperation:(operation,args,binding)=>dispatch('catalog',{operation,args,binding}),
    activatePersonalPoint:(point,binding)=>dispatch('activatePoint',{point,binding}),
    focus:()=>{void dispatch('focus',{viewId:spec.id}).catch(()=>{});},
    on:(event,listener)=>{const set=entry.listeners.get(event)??new Set();set.add(listener);entry.listeners.set(event,set);},
    removeListener:(event,listener)=>entry.listeners.get(event)?.delete(listener)},
    layout:layout=>dispatch('layout',{viewId:spec.id,...layout}),history:action=>dispatch('history',{viewId:spec.id,action}),
    flush:()=>phaseDispatch('flush',{viewId:spec.id}),stop:()=>phaseDispatch('stop',{viewId:spec.id}),
    close:async()=>{entry.destroyed=true;const result=await phaseDispatch('close',{viewId:spec.id});views.delete(spec.id);return result;}};
  }
 }});
 function accept(frame){
  try{
   if(closed||frame.protocol!==2||frame.generation!==generation)throw fail('stale');encodeFrame(frame);
   if(frame.kind==='personal.view.response'){
    const result=Object.hasOwn(frame,'result');if(!exact(frame,['protocol','generation','kind','requestId','method',result?'result':'error']))throw fail('denied');
    const p=pending.get(frame.requestId);if(!p||p.method!==frame.method)throw fail('stale');
    if(!result&&(!exact(frame.error,['code'])||!['unknown','denied','stale','unavailable','busy'].includes(frame.error.code)))throw fail('denied');
    pending.delete(frame.requestId);budget.release(p.bytes);
    if(result)p.resolve(frame.result);else{if(frame.error.code==='unknown')unknown=true;p.reject(fail(frame.error.code));}return true;
   }
   if(frame.kind!=='personal.view.event'||!identity(frame.viewId))throw fail('denied');
   const e=views.get(frame.viewId);if(!e||e.destroyed)return true;
   const base=['protocol','generation','kind','viewId','event'];
   if(frame.event==='navigationStarting'){
    if(!exact(frame,[...base,'navigationId','url','epoch'])||!Number.isSafeInteger(frame.navigationId)||!Number.isSafeInteger(frame.epoch)||frame.epoch<1)throw fail('denied');
    const ticket=e.callbacks.navigationStarting(frame.url);if(!ticket||ticket.epoch!==frame.epoch)throw fail('stale');
    e.url=frame.url;e.epoch=ticket.epoch;e.loading=true;e.tickets.clear();e.tickets.set(frame.navigationId,ticket);for(const listener of e.listeners.get('did-start-navigation')??[])listener({},frame.url,false,true);
   }else if(frame.event==='navigationCompleted'){
    if(!exact(frame,[...base,'navigationId','epoch','ok','back','forward']))throw fail('denied');const ticket=e.tickets.get(frame.navigationId);if(!ticket||ticket.epoch!==frame.epoch)return true;e.tickets.delete(frame.navigationId);
    if(e.callbacks.navigationCompleted(ticket,frame)){e.loading=false;for(const listener of e.listeners.get('did-finish-load')??[])listener();}
   }else if(frame.event==='popup'){
    if(!exact(frame,[...base,'url','epoch']))throw fail('denied');if(service.snapshot().views.some(v=>v.viewId===frame.viewId&&v.navigationEpoch===frame.epoch))void e.callbacks.popup(frame.url).catch(()=>{unknown=true;});
   }else if(frame.event==='sourceChanged'){
    if(!exact(frame,[...base,'url','previousEpoch','epoch','back','forward'])||typeof frame.url!=='string'||!Number.isSafeInteger(frame.previousEpoch)||frame.previousEpoch<1||frame.epoch!==frame.previousEpoch+1||typeof frame.back!=='boolean'||typeof frame.forward!=='boolean')throw fail('denied');
    if(e.epoch!==frame.previousEpoch)throw fail('stale');
    e.url=frame.url;
    const ticket=e.callbacks.sameDocumentChanged(frame.url,frame);
    if(!ticket||ticket.epoch!==frame.epoch)throw fail('stale');
    e.epoch=ticket.epoch;e.loading=false;e.tickets.clear();
    for(const listener of e.listeners.get('did-start-navigation')??[])listener({},frame.url,true,true);
    for(const listener of e.listeners.get('did-finish-load')??[])listener();
   }else if(['download','permission'].includes(frame.event)){
    if(!exact(frame,[...base,'epoch']))throw fail('denied');if(frame.event==='download')e.callbacks.download();else e.callbacks.permission();
   }else if(frame.event==='navigationDenied'){
    if(!exact(frame,[...base,'epoch']))throw fail('denied');e.callbacks.navigationStarting('https://offline-blocked.invalid/');
   }else if(frame.event==='closed'){if(!exact(frame,base))throw fail('denied');e.destroyed=true;e.callbacks.closed();}
   else throw fail('denied');return true;
  }catch{disconnect();onFatal();return false;}
 }
 function closeOwned(){return closing??=(async()=>{
  const flushed=await service.flush();const stopped=await service.stop();const result=await service.close();
  await fixture?.close();
  if(pending.size)await new Promise(resolve=>{const check=()=>{if(!pending.size||closed)resolve();else setTimeout(check,5);};check();});
  return {persisted:flushed.persisted===true,dirty:flushed.dirty!==false,busy:false,confirmed:result.confirmed===true&&stopped.confirmed===true&&!unknown,unknown:unknown||result.unknown===true||stopped.unknown===true};
 })();}
 function disconnect(){if(closed)return;closed=true;unknown=true;for(const p of pending.values()){budget.release(p.bytes);p.reject(fail('unknown'));}pending.clear();void service.close();void fixture?.close();}
 return Object.freeze({accept,async request(frame){validatePersonalEnvelope(frame,generation);if((unknown||closing)&& !['snapshot','status','close'].includes(frame.method))throw fail('unknown');
  switch(frame.method){case 'close':return closeOwned();case 'snapshot':return service.snapshot();case 'command':return service.command(frame.params.context,frame.params.input);case 'occlusion':await service.setOccluded(frame.params.value);return service.snapshot();case 'fixture':if(!fixture)throw fail('unavailable');return {origins:fixture.map.origins,sourceHashes:fixture.sourceHashes};case 'status':return {...service.status(),unknown:unknown||service.status().unknown};default:return service[frame.method]();}},
  lifecycle:{status:()=>({...service.status(),unknown:unknown||service.status().unknown}),flush:()=>service.flush(),stop:()=>service.stop(),close:closeOwned},
  disconnect
 });
}
