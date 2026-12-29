// Private composition on the inherited protocol-2 pipe. Source policy remains
// in Customize, BackgroundEngine, notification/tray owners and Settings.
import {AsyncLocalStorage} from 'node:async_hooks';
import {frameByteLength} from '../shared/native-host-protocol.mjs';
import {createNativeToolsTransport} from './native-tools-store.mjs';
import {createNativeToolsFixture} from './native-tools-fixture.mjs';
import {createNativeBackgroundAdapter} from './native-background-adapter.mjs';
import {createBackgroundEngine} from '../../electron/background-engine.mjs';
import {openNativeBackgroundPreferences} from './native-background-preferences.mjs';

const CAPABILITY='background.fixture.v1';
const CALLBACK_BYTES=64*1024;
const error=code=>Object.assign(Error('Native platform '+code+'.'),{code});
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
export function createNativePlatformHost({generation,send,budget,onFatal,controller,fixtureRoot,dataDir}) {
 const parents=new AsyncLocalStorage(),pending=new Map(),listeners=new Set(),actions=new Set(),callbacks=new Map(),seenCallbacks=new Set();
 // Only the private native action handler enters this context. It carries its
 // ticket through BackgroundEngine's existing no-argument openWindow callback;
 // Settings/public commands cannot create or replace callback authority.
 const callbackContext=new AsyncLocalStorage();
 let sequence=0,session,identity,opening,toolsSource,backgroundSource,engine,closing,unknown=false,terminated=false,windowState=null;
 async function openWindow(options={}){if(closing)throw error('unavailable');const result=await request('openWindow',{},false,options.nativeTicketId??callbackContext.getStore());if(result?.status!=='completed'||result.handled!==true)throw error('unavailable');}
 const tools=createNativeToolsTransport({generation,send,budget,onFatal});
 function request(method,params={},settingsOnly=false,nativeTicketId=null) {
  const parent=parents.getStore();
  if(!nativeTicketId&&method==='backgroundState')nativeTicketId=callbackContext.getStore();
  const callback=nativeTicketId?callbacks.get(nativeTicketId):null;
  if(nativeTicketId&&(!callback||callback.busy))return Promise.reject(error('unavailable'));
  const parentRequestId=nativeTicketId??(settingsOnly?parent?.requestId:session?.parentRequestId??parent?.requestId);
  if(terminated||!parentRequestId||settingsOnly&&parent?.kind!=='settings.native.request'&&!(method==='bootstrap'&&parent?.kind==='request'&&parent?.method==='hello'))return Promise.reject(error('unavailable'));
  const frame={protocol:2,generation,kind:'background.native.request',capability:session?.capability??CAPABILITY,parentRequestId,requestId:`background-${++sequence}`,method,params};
  const bytes=Math.max(frameByteLength(frame),4096);
  if(callback?bytes>CALLBACK_BYTES:!budget.tryAcquire(bytes,parentRequestId))return Promise.reject(error('unavailable'));
  if(callback)callback.busy=true;
  return new Promise((resolve,reject)=>{
   pending.set(frame.requestId,{frame,bytes,resolve,reject,callback});
   try{if(send(frame)===false)throw error('unknown');}catch{unknown=true;onFatal?.();reject(error('unknown'));}
  });
 }
 function accept(frame) {
  if(frame.kind==='tools.store.response')return tools.accept(frame);
  try {
   frameByteLength(frame);
   if(frame.kind==='background.native.event') {
    if(!session||!exact(frame,['protocol','generation','kind','capability','parentRequestId','event'])||frame.protocol!==2||frame.generation!==generation||frame.capability!==session.capability||frame.parentRequestId!==session.parentRequestId)throw error('denied');
    if(frame.event?.kind==='window-state') {
     const value=frame.event;
     if(!exact(value,['kind','generation','ownerId','windowId','visible','focused'])||value.generation!==identity.generation||value.ownerId!==identity.ownerId||value.windowId!==identity.windowId||typeof value.visible!=='boolean'||typeof value.focused!=='boolean'||value.focused&&!value.visible)throw error('denied');
     windowState={visible:value.visible,focused:value.focused};
    }else {
     const value=frame.event;
     if(!['action','tray'].includes(value?.kind)||value.generation!==identity.generation||value.ownerId!==identity.ownerId||value.windowId!==identity.windowId||typeof value.id!=='string'||!value.id||value.id.length>200||seenCallbacks.has(value.id)||seenCallbacks.size>=4096||callbacks.size)throw error('denied');
     if(!budget.tryAcquirePair?.(CALLBACK_BYTES,CALLBACK_BYTES))throw error('unavailable');
     seenCallbacks.add(value.id);callbacks.set(value.id,{busy:false});
    if(frame.event?.kind==='action') {
     const value=frame.event;
     if(value.generation!==identity.generation||value.ownerId!==identity.ownerId||value.windowId!==identity.windowId||typeof value.id!=='string')throw error('denied');
     const operation=callbackContext.run(value.id,async()=>{
      if(closing){await request('ack',{id:value.id,handled:false},false,value.id);return;}
      // A native Quit ticket retires before root starts all-domain shutdown.
      if(value.action?.kind==='quit'){await request('ack',{id:value.id,handled:true},false,value.id);await request('quit');return;}
      let handled=false;
      try{if(value.action?.kind==='open-window')await openWindow();else if(value.action?.kind==='set-background')await background.command({type:'set',enabled:value.action.enabled});else throw error('denied');handled=true;}
      catch(failure){if(!['unavailable','denied','stale'].includes(failure?.code))unknown=true;}
      await request('ack',{id:value.id,handled},false,value.id);
     });
     actions.add(operation);void operation.finally(()=>actions.delete(operation)).catch(()=>{unknown=true;});
    }else for(const listener of listeners)listener(frame.event);
    }
    return true;
   }
   const entry=pending.get(frame.requestId),field=Object.hasOwn(frame,'result')?'result':'error';
   if(!entry||!exact(frame,['protocol','generation','kind','capability','parentRequestId','requestId','method',field])||frame.protocol!==2||frame.generation!==generation||frame.kind!=='background.native.response'||frame.capability!==entry.frame.capability||frame.parentRequestId!==entry.frame.parentRequestId||frame.method!==entry.frame.method)throw error('denied');
   pending.delete(frame.requestId);
   if(entry.callback)entry.callback.busy=false;else budget.release(entry.bytes,entry.frame.parentRequestId);
   if(field==='error'){if(!exact(frame.error,['code'])||!['denied','unavailable','stale','unknown'].includes(frame.error.code))throw error('denied');if(frame.error.code==='unknown')unknown=true;entry.reject(error(frame.error.code));}
   else {if(entry.callback&&entry.frame.method==='ack'&&frame.result?.status==='completed'){callbacks.delete(entry.frame.parentRequestId);budget.release(CALLBACK_BYTES,entry.frame.parentRequestId);budget.release(CALLBACK_BYTES,entry.frame.parentRequestId);}entry.resolve(frame.result);}
   return true;
  }catch{unknown=true;onFatal?.();return false;}
 }
 async function ready() {
  return opening??=(async()=>{
   const status=await request('bootstrap',{},true);
   if(!status||status.status!=='completed'||!exact(status.session,['parentRequestId','capability'])||typeof status.session.capability!=='string'||!/^[a-f0-9]{64}$/.test(status.session.capability)||status.session.parentRequestId!=='native-background-session'||status.identity?.generation!==1||status.identity.ownerId!=='background-fixture'||status.identity.windowId!=='continuation-fixture')throw error('unavailable');
   session=Object.freeze({...status.session});identity=Object.freeze({...status.identity});
   if(status.toolsAvailable===true)toolsSource=createNativeToolsFixture({stores:tools.stores,controller,fixtureRoot,dataDir});
   const platform={notificationsAvailable:false,trayAvailable:status.trayAvailable===true,
    configureNotifications:({preferences,scope})=>request('configure',{preferences,scope},true),
    // request() sends immediately. Token revocation is not put behind a queue.
    revokeNotificationScope:({scope})=>request('revokeScope',{scope}),
    updateTray:value=>request('menu',{menu:{unread:value.unread,recent:value.recent,unreadCount:value.unreadCount,unreadOmitted:value.unreadOmitted,recentOmitted:value.recentOmitted,backgroundEnabled:value.backgroundEnabled}}),
    acknowledgeTray:({id,handled})=>request('ack',{id,handled},false,id),
    notify:async()=>({delivery:'unsupported'}),
    subscribe(listener){listeners.add(listener);return()=>listeners.delete(listener);},
    close:()=>request('close'),
   };
   if(!platform.trayAvailable)delete platform.updateTray;
   const preferences=await openNativeBackgroundPreferences({fixtureRoot,dataDir});
   engine=await createBackgroundEngine({dataDir,...preferences,createTray:()=>{if(!platform.trayAvailable)throw error('unavailable');return{destroy(){}};},openWindow,windowOpen:()=>windowState?.visible===true,quit:()=>{void request('quit').catch(()=>{unknown=true;});},isBusy:()=>pending.size>0||actions.size>0});
   await request('backgroundState',{enabled:engine.snapshot().enabled});
   backgroundSource=createNativeBackgroundAdapter({identity,platform,controller,getBackground:()=>engine.snapshot(),window:{open:openWindow,isFocused:()=>windowState?.focused===true,send:ticket=>{
    if(ticket?.type==='tray-failed')return;
    const action=(async()=>{
     let handled=false;
     try{
      if(ticket.command?.type==='open-chat'){
       const state=controller.getState(),task=state.tasks?.find(task=>task.id===ticket.command.taskId&&!task.archived);
       if(!task)throw error('unavailable');
       const result=await controller.dispatch({type:'selectTask',id:task.id});
       if(result?.error||controller.getState().task?.id!==task.id)throw error('unavailable');
      }
      let delivered=ticket;
      if(ticket.command?.type==='feedback'){
       const runtime=controller.getState().runtime??{},clean=value=>String(value??'unknown').replace(/[\x00-\x1f\x7f]/g,' ').slice(0,80);
       delivered={...ticket,feedback:{runtime:clean(runtime.status),transport:clean(runtime.transport),version:clean(runtime.hostVersion??runtime.sdkVersion)}};
      }
      const result=await request('deliverTray',{ticket:delivered},false,ticket.nativeTicketId);
      handled=result?.status==='completed'&&result.handled===true;
      if(handled&&ticket.command?.type==='open-chat'&&ticket.command.activityIds.length){const receipt=await controller.dispatch({type:'setActivityRead',ids:ticket.command.activityIds,read:true});if(receipt?.error)handled=false;}
     }catch(error){if(error?.code==='unknown')unknown=true;}
     await backgroundSource.ackTray({id:ticket.id,handled});
    })();
    actions.add(action);void action.finally(()=>actions.delete(action)).catch(()=>{unknown=true;});
   }}});
   backgroundSource.ready();
   return status;
  })();
 }
 const customize={async dispatch(command){await ready();if(!toolsSource)throw error('unavailable');return toolsSource.dispatch(command);}};
 const notifications={capabilities:()=>backgroundSource?.capabilities()??{notificationsAvailable:false,trayAvailable:false},async configureBound(...args){await ready();return backgroundSource.configureBound(...args);},revokeScope(scope){return backgroundSource?.revokeScope(scope)??Promise.resolve({status:'completed'});}};
 const background={async command(command){await ready();const result=await engine.command(command);if(command.type==='set')await request('backgroundState',{enabled:result.enabled});return result;}};
 return {customize,notifications,background,accept,
  initialize(request){return parents.run(request,ready);},
  run(request,operation){return parents.run(request,()=>tools.run(request.requestId,async()=>{await ready();return operation();}));},
  shutdownState:()=>({blocked:unknown||tools.status().unknown||backgroundSource?.status().unknown===true,unknown}),
  close(){return closing??=(async()=>{
   if(opening)await opening.catch(()=>{unknown=true;});
   while(actions.size)await Promise.allSettled([...actions]);
   const source=await toolsSource?.close();if(source?.unknown)unknown=true;
   const stores=await tools.close();if(stores.unknown)unknown=true;
   while(actions.size)await Promise.allSettled([...actions]);
   await engine?.close();
   const native=await backgroundSource?.close();if(native?.unknown)unknown=true;
   if(pending.size||callbacks.size)unknown=true;
   return{ownerId:'platform-source',persisted:!unknown,dirty:false,busy:pending.size>0,confirmed:!unknown,unknown};
  })();},
  hostTerminated(){terminated=true;tools.hostTerminated();if(pending.size||callbacks.size)unknown=true;for(const entry of pending.values()){if(!entry.callback)budget.release(entry.bytes,entry.frame.parentRequestId);entry.reject(error('unknown'));}pending.clear();for(const id of callbacks.keys()){budget.release(CALLBACK_BYTES,id);budget.release(CALLBACK_BYTES,id);}callbacks.clear();},
 };
}
