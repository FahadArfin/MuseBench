import {createRunNotifier, validateNotificationPreferences} from '../../electron/notifications.mjs';
import {traySections} from '../../electron/notification-tray.mjs';
import {createTrayNavigation} from '../../electron/tray-navigation.mjs';

const identifier = value => typeof value === 'string' && /^[A-Za-z0-9_.:-]{1,200}$/.test(value);
const clean = value => value?.persisted === true && value.dirty === false && value.busy === false && value.unknown === false;
function captureScope(value) {
  const keys=['scopeId','generation','accountGeneration','expectedRevision'];
  const id=value=>typeof value==='string'&&/^[A-Za-z0-9][A-Za-z0-9_:./-]{0,199}$/.test(value)&&!value.includes('..');
  if(!value||Object.keys(value).length!==keys.length||keys.some(key=>!Object.hasOwn(value,key))||!id(value.scopeId)||!id(value.generation)||
      !Number.isSafeInteger(value.accountGeneration)||value.accountGeneration<0||!Number.isSafeInteger(value.expectedRevision)||value.expectedRevision<0)return null;
  return Object.freeze({scopeId:value.scopeId,generation:value.generation,accountGeneration:value.accountGeneration,expectedRevision:value.expectedRevision});
}

/** Host-only source policy adapter. platform is a private, already authenticated
 * native owner, never a browser bridge. It supplies fixed typed operations only.
 * No microphone, process launcher, registration, or arbitrary command hook exists.
 */
export function createNativeBackgroundAdapter({identity, platform, controller, window, getBackground=()=>({enabled:false}), timeoutMs=6000}={}) {
  if (!Number.isSafeInteger(identity?.generation) || identity.generation < 1 || !identifier(identity.ownerId) || !identifier(identity.windowId) ||
      !platform || ['getState','subscribe','recordDelivery'].some(key=>typeof controller?.[key]!=='function') ||
      ['open','send','isFocused'].some(key=>typeof window?.[key]!=='function') || typeof getBackground!=='function' || !Number.isSafeInteger(timeoutMs) || timeoutMs<1 || timeoutMs>30000) throw Error('Invalid native background owner.');
  const binding=Object.freeze({...identity}), pending=new Set(), seen=new Set(), nativeTickets=new Map(), admittedNative=new Set(), scopes=new Set(), revocations=new Map();
  let closing=false, closed=false, unknown=false, shutdown, currentNative=null, nextNative=null, delivered=false;
  let trayUpdate=null, trayUpdating=false;
  let trayDispatch=Promise.resolve(), trayAdmissions=0;
  let notificationsAvailable=platform.notificationsAvailable===true;
  const live=()=>!closing&&!closed;
  const owned=value=>value&&value.generation===binding.generation&&value.ownerId===binding.ownerId&&value.windowId===binding.windowId;
  function trackReceipt(promise) {
    pending.add(promise);promise.then(()=>pending.delete(promise),()=>pending.delete(promise));return promise;
  }
  const track=operation=>trackReceipt(Promise.resolve().then(operation));
  function revokeScope(value) {
    const scope=captureScope(value);if(!scope||closed)return Promise.resolve({status:'denied'});
    const key=JSON.stringify(scope);
    if(revocations.has(key))return revocations.get(key);
    if(revocations.size>=4096){unknown=true;return Promise.resolve({status:'unknown'});}
    const matching=[...scopes].filter(entry=>entry.key===key);
    for(const entry of matching)entry.revoked=true;
    // Invoke the host atomic fence now; only its asynchronous receipt is tracked.
    const promise=trackReceipt((async()=>{
      if(typeof platform.revokeNotificationScope!=='function') {
        if(matching.some(entry=>entry.dispatched)){unknown=true;return {status:'unknown'};}
        return {status:'unavailable'};
      }
      let result;try {result=await platform.revokeNotificationScope({...binding,scope});}catch{unknown=true;return {status:'unknown'};}
      if(result?.status!=='completed'){unknown=true;return {status:'unknown'};}
      return {status:'completed'};
    })());
    revocations.set(key,promise);return promise;
  }
  async function acknowledge(id,handled) {
    if(typeof platform.acknowledgeTray!=='function'){unknown=true;return false;}
    try {const result=await track(()=>platform.acknowledgeTray({...binding,id,handled}));if(result?.status!=='completed'){unknown=true;return false;}admittedNative.delete(id);return true;}
    catch{unknown=true;return false;}
  }
  const navigation=createTrayNavigation({openWindow:async()=>{if(live())await window.open({nativeTicketId:currentNative});},
    send:ticket=>{if(!live()||!currentNative)throw Error('Background owner closed.');nativeTickets.set(ticket.id,currentNative);delivered=true;window.send({...ticket,nativeTicketId:currentNative});},
    onFailure:()=>{if(live())window.send({type:'tray-failed'});}});
  const notifier=createRunNotifier({isFocused:()=>!live()||window.isFocused(),report:(id,status)=>{if(live())controller.recordDelivery(id,status);},
    send:(options,receipt)=>{
      if(!live())return;
      if(pending.size>=64){receipt.delivery('failed');return;}
      void track(async()=>{
        let result;
        try {result=await platform.notify?.({...binding,runId:receipt.id,taskId:receipt.taskId,...options});}catch{result={delivery:'failed'};}
        if(!live())return;
        const delivery=['submitted','failed','unsupported'].includes(result?.delivery)?result.delivery:'unsupported';
        if(delivery==='unsupported')notificationsAvailable=false;
        if(delivery!=='submitted')receipt.delivery(delivery);
      });
    }});
  function observe(state) {
    if(!live())return;
    notifier.observe(state);
    if(typeof platform.updateTray==='function') {
      // This is a replaceable menu snapshot, never a request receipt or action.
      trayUpdate={...binding,...traySections(state),backgroundEnabled:getBackground().enabled===true};
      if(!trayUpdating) {
        trayUpdating=true;
        void track(async()=>{
          try {while(live()&&trayUpdate) {
            const value=trayUpdate;trayUpdate=null;
            try {const result=await platform.updateTray(value);if(result?.status==='unknown')unknown=true;}catch{unknown=true;}
          }} finally {trayUpdating=false;}
        });
      }
    }
  }
  function event(value) {
    if(!live()||!owned(value)||value.kind!=='tray'||typeof value.id!=='string'||value.id.length>1024||seen.has(value.id)||seen.size>=4096)return Promise.resolve(false);
    if(trayAdmissions>=64){unknown=true;return Promise.resolve(false);}
    seen.add(value.id);admittedNative.add(value.id);trayAdmissions++;
    // Source navigation creates its ticket before awaiting window.open. Serialize
    // those admissions so a later callback cannot replace its native association.
    const operation=trayDispatch.then(async()=>{
      if(!live())return false;
      const previous=delivered?nextNative:currentNative;
      if(delivered)nextNative=value.id;else currentNative=value.id;
      try {
        const requested=navigation.request(value.command);
        if(previous)await acknowledge(previous,false);
        await requested;
        if(!delivered){await acknowledge(value.id,false);if(currentNative===value.id)currentNative=null;}
        return live();
      } catch {await acknowledge(value.id,false);return false;}
    }).finally(()=>{trayAdmissions--;});
    trayDispatch=operation.catch(()=>{});
    return trackReceipt(operation);
  }
  const offNative=platform.subscribe?.(event),offController=controller.subscribe(observe);
  observe(controller.getState());
  async function close() {
    if(shutdown)return shutdown;
    closing=true;navigation.close();offNative?.();offController?.();
    for(const entry of scopes)void revokeScope(entry.scope);
    shutdown=(async()=>{
      let timer;
      const drain=async()=>{
        await Promise.allSettled([...pending]);
        // Every admitted ticket is explicitly retired before native owner destruction.
        for(const id of admittedNative)await acknowledge(id,false);
        const receipt=await platform.close?.({...binding});
        if(!clean(receipt)||receipt.confirmed!==true)unknown=true;
      };
      try {await Promise.race([drain(),new Promise((_,reject)=>{timer=setTimeout(()=>reject(Error('unknown')),timeoutMs);})]);}
      catch {unknown=true;} finally {clearTimeout(timer);closed=true;nativeTickets.clear();}
      return {ownerId:binding.ownerId,persisted:!unknown,dirty:false,busy:unknown,unknown,confirmed:!unknown};
    })();return shutdown;
  }
  return {
    async configureBound(context,value,stillCurrent) {
      if(!live())return {status:'denied'};
      if(pending.size>=64)return {status:'unavailable'};
      const scope=captureScope(context);if(!scope)return {status:'denied'};
      const key=JSON.stringify(scope);if(revocations.has(key))return {status:'stale'};
      let preferences;try {preferences=validateNotificationPreferences(value);}catch{return {status:'denied'};}
      if(typeof stillCurrent!=='function'||!stillCurrent())return {status:'stale'};
      if(typeof platform.configureNotifications!=='function')return {status:'unavailable'};
      const entry={scope,key,revoked:false,dispatched:false};scopes.add(entry);
      const current=()=>!entry.revoked&&stillCurrent();
      return track(async()=>{try {
        if(!live())return {status:'denied'};
        if(!current())return {status:'stale'};
        entry.dispatched=true;
        let result;try {result=await platform.configureNotifications({...binding,preferences,scope},current);}catch{unknown=true;return {status:'unknown'};}
        // Unknown is an operation outcome and outranks a later scope change.
        if(!['completed','stale','denied','unavailable'].includes(result?.status)){unknown=true;return {status:'unknown'};}
        if(!live())return {status:'denied'};
        if(!current())return {status:'stale'};
        if(result?.status!=='completed') {
          const status=['stale','denied','unavailable'].includes(result?.status)?result.status:'unknown';
          if(status==='unknown')unknown=true;
          return {status};
        }
        notifier.configure(preferences);return {status:'completed'};
      } finally {scopes.delete(entry);}});
    },
    revokeScope,
    ready(){if(live())navigation.ready();},
    async ackTray(value) {
      if(!live()||!nativeTickets.has(value?.id)||typeof value.handled!=='boolean'||Object.keys(value).some(key=>!['id','handled'].includes(key)))return false;
      const nativeId=nativeTickets.get(value.id),previous=currentNative;
      currentNative=nextNative;nextNative=null;delivered=false;
      if(!navigation.ack(value)){currentNative=previous;return false;}
      nativeTickets.delete(value.id);return acknowledge(nativeId,value.handled);
    },
    dictation:async()=>({status:'denied'}),
    capabilities:()=>({notificationsAvailable:live()&&notificationsAvailable,trayAvailable:live()&&platform.trayAvailable===true}),
    status:()=>({persisted:!unknown,dirty:false,busy:pending.size>0||closing&&!closed,unknown}),
    flush:async()=>({persisted:!unknown,dirty:false}),stop:close,close,
  };
}
