// Host-only leaf adapter. Inject existing source owners, never remote IPC.
import {createHash, randomUUID} from 'node:crypto';
import {DEFAULT_PREFERENCES, normalizePreferences, readPreferences, writePreferences} from '../ui/preferences.mjs';
import {modelSettingsView} from '../shared/model-settings.mjs';
import {validateRunOptions} from '../shared/run-options.mjs';
import {createBoundCodeOperation} from '../controller/native-code-boundary.mjs';
const sections=['appearance','runtime','tools','integrations','background','diagnostics'];
const object=x=>x&&typeof x==='object'&&!Array.isArray(x);
const keys=(x,allowed)=>object(x)&&Object.keys(x).every(key=>allowed.includes(key));
const text=(x,max=160)=>typeof x==='string'?x.replace(/[\u0000-\u001f\u007f]/g,' ').slice(0,max):'';
const id=x=>typeof x==='string'&&/^[A-Za-z0-9][A-Za-z0-9_:./-]{0,199}$/.test(x)&&!x.includes('..');
const digest=x=>createHash('sha256').update(JSON.stringify(x)).digest('hex');
const outcome=status=>({status});
const status=x=>['ready','error','unavailable','running','connected','disconnected','idle','busy','available','current','checking','downloaded','unsupported','downloading','installing','restart-required'].includes(x)?x:'unavailable';
const available=value=>({status:'completed',...value});
const unavailable=()=>({status:'unavailable'});
function consentIdentity(server) {
  const transport = ['stdio', 'streamable_http'].includes(server.transport) ? server.transport : 'unavailable';
  let address = '';
  if (transport === 'streamable_http') {
    try {
      const destination = new URL(server.address);
      if (destination.protocol === 'https:') address = text(destination.origin + destination.pathname, 2000);
    } catch { /* No executable/destination identity means no consent grant. */ }
  } else if (transport === 'stdio' && typeof server.address === 'string') {
    const command = text(server.address, 200);
    if (!/[?&#]|(?:bearer|password|token|secret|api[_-]?key)\s*[:=]/i.test(command)) address = command;
  }
  return {transport, address, reviewable: address.length > 0};
}
export function createSettingsServiceAdapter({getScope,storage,controller,customize,billing,personal,background,notifications,diagnostics,updates,secureInput}={}) {
 if(typeof getScope!=='function')throw Error('Settings scope authority required');
 let revision=0,current=null,closed=false,closing=false,unknown=false,pending=0;
 const inflight=new Set();
 const modelOwners=new WeakMap();
 const revocations=new Set();
 function revokeCurrent(){
  if(!current||typeof notifications?.revokeScope!=='function')return;
  // Invoke before changing the authoritative tuple. In particular, do not put
  // this call behind a Promise/mutation queue; the native hook revokes atomics.
  let result;try{result=notifications.revokeScope({scopeId:current.scopeId,generation:current.generation,accountGeneration:current.accountGeneration,expectedRevision:revision});}catch{unknown=true;return;}
  const promise=Promise.resolve(result).then(value=>{if(value?.status!=='completed')unknown=true;},()=>{unknown=true;});
  revocations.add(promise);void promise.finally(()=>revocations.delete(promise));
 }
 function advance(){revokeCurrent();revision++;}
 const capture=()=>{const s=getScope();if(!keys(s,['scopeId','generation','accountGeneration'])||!id(s.scopeId)||!id(s.generation)||!Number.isSafeInteger(s.accountGeneration)||s.accountGeneration<0)throw Error('Settings scope unavailable');return {...s};};
 const same=(a,b)=>a.scopeId===b.scopeId&&a.generation===b.generation&&a.accountGeneration===b.accountGeneration;
 const live=s=>!closed&&!closing&&same(s,capture());
 function base(s){return {...s,revision,appearance:unavailable(),runtime:unavailable(),modelOptions:{status:'unavailable',models:[],digest:''},tools:{status:'unavailable',skills:[],plugins:[],servers:[],digest:''},integrations:unavailable(),background:unavailable(),diagnostics:unavailable()};}
 function reset(s){if(!current||!same(current,s)){advance();current=base(s);}}
 function tracked(operation){const promise=operation();inflight.add(promise);void promise.finally(()=>inflight.delete(promise)).catch(()=>{});return promise;}
 async function load(section){
  if(section==='appearance')return available({preferences:readPreferences(storage),writable:!!storage&&typeof storage.setItem==='function'});
  if(section==='runtime'){
   if(!controller?.getState)return unavailable();
   const state=controller.getState(),runtime=state.runtime??{},options=state.task?.runOptions??state.runOptions??{reasoning:'high',approval:'ask'};
   const models=(runtime.modelCatalog?.models??[]).slice(0,200).filter(row=>id(row.id)&&Array.isArray(row.efforts)).map(row=>({id:row.id,label:text(row.label)||row.id,efforts:row.efforts.filter(x=>['none','minimal','low','medium','high','xhigh','max','ultra'].includes(x)),isDefault:row.isDefault===true}));
   const view=modelSettingsView({runtime,options});
   const owner=controller.readCodeSelection?.()??null;
   const result=available({connection:status(runtime.status),version:text(runtime.hostVersion,80),modelOptions:available({models,digest:digest({models,owner}),requested:{model:text(view.requested.model),effort:view.requested.effort,unavailable:view.requested.unavailable},observed:view.observed?{model:text(view.observed.model),id:text(view.observed.id)}:null,options:validateRunOptions(options)})});
   modelOwners.set(result,owner);
   return result;
  }
  if(section==='tools'){
   if(!customize?.dispatch)return unavailable();const {state}=await customize.dispatch({type:'refresh'});if(!state)return unavailable();
   // Source consent identity is necessary to approve the exact program/service.
   // Arguments, query strings, credentials, instructions and source errors stay out.
   const value={skills:(state.skills??[]).slice(0,200).map(x=>({id:text(x.id,200),title:text(x.title),activation:['on','off','user-only'].includes(x.activation)?x.activation:'user-only'})),plugins:(state.plugins??[]).slice(0,200).map(x=>({id:text(x.id,200),title:text(x.title),enabled:x.enabled===true,valid:x.valid===true})),servers:(state.servers??[]).slice(0,200).map(x=>({name:text(x.name),revision:text(x.revision,256),...consentIdentity(x),enabled:x.enabled===true,reviewed:x.reviewed===true,oauth:x.oauth===true})),pluginRevision:typeof state.pluginRevision==='string'?text(state.pluginRevision,256):null};
   return {status:state.available?'completed':'unavailable',...value,digest:digest(value)};
  }
  if(section==='integrations'){
   const value=billing?.status?await billing.status():null;
   return {status:value?'completed':'unavailable',coding:value?{mode:['cli','account','api'].includes(value.mode)?value.mode:'cli',status:status(value.status),hasApiKey:value.hasApiKey===true,busy:value.busy===true}:null,personalAvailable:typeof personal?.command==='function',secureInputAvailable:typeof secureInput?.submitReceipt==='function'};
  }
  if(section==='background'){
   const value=background?.command?await background.command({type:'status'}):null;
   return {status:value?'completed':'unavailable',enabled:value?.enabled===true,trayAvailable:value?.trayAvailable===true,notificationsAvailable:typeof notifications?.capabilities==='function'?notifications.capabilities().notificationsAvailable===true:typeof notifications?.configure==='function'||typeof notifications?.configureBound==='function'};
  }
  const value=await diagnostics?.snapshot?.(),update=await updates?.snapshot?.();
  return {status:value||update?'completed':'unavailable',version:text(value?.version,80),connection:status(value?.status),update:status(update?.status),updateVersion:text(update?.availableVersion??update?.downloadedVersion??update?.version,80)};
 }
 function snapshot(section='appearance'){return tracked(async()=>{
  if(!sections.includes(section))return outcome('denied');if(closed||closing)return unavailable();const s=capture();reset(s);const started=revision;
   try{const value=await load(section);if(!live(s)||revision!==started)return outcome('stale');advance();current[section]=value;if(section==='runtime'){current.modelOptions=value.modelOptions??base(s).modelOptions;delete current.runtime.modelOptions;}current.revision=revision;return structuredClone(current);}catch{return live(s)?unavailable():outcome('stale');}
 });}
 function guard(context){
  if(unknown)return 'unknown';if(closed||closing)return 'unavailable';
  if(!keys(context,['scopeId','generation','accountGeneration','expectedRevision'])||!Number.isSafeInteger(context.expectedRevision))return 'denied';
  const s=capture();reset(s);if(!same(context,s)||context.expectedRevision!==revision)return 'stale';if(pending)return 'denied';return null;
 }
 async function prepareModelMutation(context, input, scope) {
  if (!keys(input, ['type','id','catalogDigest']) || !id(input.id)) return outcome('denied');
  if (current.modelOptions.status !== 'completed') return unavailable();
  if (input.catalogDigest !== current.modelOptions.digest) return outcome('stale');
  const latest = await load('runtime').catch(() => null);
  if (!latest) return unavailable();
  if (!live(scope) || context.expectedRevision !== revision || latest.modelOptions?.digest !== input.catalogDigest) return outcome('stale');
  if (!latest.modelOptions.models.some(row => row.id === input.id && row.efforts.includes(latest.modelOptions.options.reasoning))) return outcome('denied');
  if (typeof controller.dispatchBoundCode !== 'function' || typeof controller.readCodeSelection !== 'function') return unavailable();
  const owner = modelOwners.get(latest);
  if (!owner) return unavailable();
  const runOptions = validateRunOptions({...latest.modelOptions.options, model: input.id});
  const operation = createBoundCodeOperation({operationId:randomUUID(), method:'code.runtime.options', params:{target:owner.target, expected:{selection:owner.selection}, runOptions}}, {capabilities:['code.fixture.v1']});
  return {operation:async() => {
    const receipt = await controller.dispatchBoundCode(operation);
    if (receipt?.dispatch === 'started' && receipt.outcome === 'applied' && receipt.value?.taskId === owner.target?.taskId && Object.entries(runOptions).every(([key,value]) => receipt.value.runOptions?.[key] === value)) return 'completed';
    if (receipt?.dispatch === 'not-started' && receipt.outcome === 'rejected') {
      if (['stale','conflict'].includes(receipt.error?.code)) return 'stale';
      if (receipt.error?.code === 'unavailable') return 'unavailable';
      return 'denied';
    }
    return 'unknown';
  }};
 }
 async function configureNotifications(context, input, scope) {
  const stillCurrent = () => live(scope) && revision === context.expectedRevision;
  if (!stillCurrent()) return 'stale';
  const preferences = {completion:input.completion, attention:input.attention, sound:input.sound};
  if (typeof notifications.configureBound === 'function') {
    // Async/native owners must check this guard in their own execution queue
    // immediately before configuring their captured source notifier.
    const receipt = await notifications.configureBound({...context}, preferences, stillCurrent);
    if (!['completed','stale','denied','unavailable'].includes(receipt?.status)) return 'unknown';
    if (!stillCurrent()) return 'stale';
    if (receipt?.status !== 'completed') return ['stale','denied','unavailable'].includes(receipt?.status) ? receipt.status : 'unknown';
  } else {
    // Exact existing createRunNotifier contract: synchronous, validated, void.
    const result = notifications.configure(preferences);
    if (result && typeof result.then === 'function') {
      // Drain an unsupported async owner, but do not certify its side effect.
      await result;
      unknown = true;
      return stillCurrent() ? 'unknown' : 'stale';
    }
    if (!stillCurrent()) return 'stale';
    if (result?.supported === false) return 'unavailable';
    if (result !== undefined && result?.supported !== true) return 'unknown';
  }
  if (!stillCurrent()) return 'stale';
  if (!writePreferences({...readPreferences(storage), notifyCompletion:input.completion, notifyAttention:input.attention, notificationSound:input.sound}, storage)) return 'unknown';
  return 'completed';
 }
 function command(context,input){return tracked(async()=>{
  const failure=guard(context);if(failure)return outcome(failure);if(!object(input))return outcome('denied');const s=capture();let operation,section;
  if(input.type==='preference'){
   if(!keys(input,['type','key','value'])||!Object.hasOwn(DEFAULT_PREFERENCES,input.key)||normalizePreferences({[input.key]:input.value})[input.key]!==input.value)return outcome('denied');if(!storage?.setItem)return unavailable();
   if (['notifyCompletion','notifyAttention','notificationSound'].includes(input.key)) {
     if (!notifications?.configure && !notifications?.configureBound) return unavailable();
     const preferences = {...readPreferences(storage), [input.key]:input.value};
     operation = () => configureNotifications(context, {completion:preferences.notifyCompletion,attention:preferences.notifyAttention,sound:preferences.notificationSound}, s);
   } else {
     operation=()=>{if(!writePreferences({...readPreferences(storage),[input.key]:input.value},storage))throw Error('Preference write unconfirmed');};
   }
   section='appearance';
  }else if(input.type==='model'){
   const prepared = await prepareModelMutation(context, input, s);
   if (!prepared.operation) return prepared;
   operation = prepared.operation;
   section = 'runtime';
  }else if(['serverAction','pluginAction','skillActivation'].includes(input.type)){
   const allowed=input.type==='serverAction'?['type','name','action','revision','catalogDigest','reviewed']:input.type==='pluginAction'?['type','id','action','revision','catalogDigest','reviewed']:['type','id','activation','catalogDigest'];
   if(!keys(input,allowed)||!id(input.name??input.id))return outcome('denied');
   if(input.type!=='skillActivation'&&(input.reviewed!==true||!['enable','disable','remove','review','login','logout'].includes(input.action))||input.type==='pluginAction'&&!['enable','disable','remove'].includes(input.action)||input.type==='skillActivation'&&!['on','off','user-only'].includes(input.activation))return outcome('denied');
   if(!customize?.dispatch)return unavailable();if(input.catalogDigest!==current.tools.digest)return outcome('stale');const latest=await load('tools').catch(()=>null);if(!latest)return unavailable();if(!live(s)||context.expectedRevision!==revision||latest.status!=='completed'||latest.digest!==input.catalogDigest)return outcome('stale');
   const item=input.type==='serverAction'?latest.servers.find(x=>x.name===input.name):input.type==='pluginAction'?latest.plugins.find(x=>x.id===input.id):latest.skills.find(x=>x.id===input.id);if(!item)return outcome('denied');if(input.type==='serverAction'&&input.revision!==item.revision||input.type==='pluginAction'&&input.revision!==latest.pluginRevision)return outcome('stale');
   if(input.type==='serverAction'&&!item.reviewable)return unavailable();
   const {catalogDigest,...source}=input;operation=()=>customize.dispatch(source);section='tools';
  }else if(input.type==='background'){
   if(!keys(input,['type','enabled'])||typeof input.enabled!=='boolean')return outcome('denied');if(!background?.command)return unavailable();operation=()=>background.command({type:'set',enabled:input.enabled});section='background';
  }else if(input.type==='notifications'){
   if (!keys(input,['type','completion','attention','sound']) || ['completion','attention','sound'].some(key => typeof input[key] !== 'boolean')) return outcome('denied');
   if ((!notifications?.configure && !notifications?.configureBound) || !storage?.setItem) return unavailable();
   operation = () => configureNotifications(context, input, s);
   section = 'appearance';
  }else if(input.type==='accountRoute'){
   if(!keys(input,['type','destination'])||!['muse','meta','connections'].includes(input.destination))return outcome('denied');if(!personal?.command)return unavailable();const route=input.destination==='muse'?{type:'navigate',destination:'bot'}:input.destination==='meta'?{type:'metaSettings',section:'general'}:{type:'metaSettings',section:'apps'};
   // Host wrapper must obtain a fresh Personal native action context; Settings
   // scopes do not authorize a browser permission or provide browser identity.
   operation=()=>personal.command(context,route);section=null;
  }else return outcome('denied');
  if(!live(s)||context.expectedRevision!==revision)return outcome('stale');if(pending)return outcome('denied');pending++;
  try {
    const result = await operation();
    const terminal = typeof result === 'string' ? result : 'completed';
    if (terminal === 'unknown') unknown = true;
    if (terminal !== 'completed') return outcome(terminal);
    if (!live(s) || context.expectedRevision !== revision) return outcome('stale');
    advance();
    current.revision = revision;
    if (section) current[section] = unavailable();
    return {status:'completed', revision};
  } catch {
    unknown = true;
    return outcome('unknown');
  } finally { pending--; }
 });}
 function submitSecure(context,input) {
  return tracked(async() => {
    const failure = guard(context);
    if (failure) return outcome(failure);
    if (!keys(input,['kind','receiptId']) || input.kind !== 'apiKey' || !id(input.receiptId)) return outcome('denied');
    if (!secureInput?.submitReceipt) return unavailable();
    const scope = capture();
    pending++;
    try {
      const result = await secureInput.submitReceipt({...scope,expectedRevision:revision,kind:'apiKey',receiptId:input.receiptId},()=>live(scope)&&revision===context.expectedRevision);
      if (!['completed','denied','unavailable'].includes(result?.status)) {
        unknown = true;
        return outcome('unknown');
      }
      if (!live(scope) || revision !== context.expectedRevision) return outcome('stale');
      if (result.status === 'completed') {
        advance();
        current.revision = revision;
        current.integrations = unavailable();
        return {status:'completed',revision};
      }
      return outcome(result.status);
    } catch {
      unknown = true;
      return outcome('unknown');
    } finally { pending--; }
  });
 }
 return {snapshot,command,submitSecure,observeScope(){const s=capture();reset(s);},status:()=>({busy:pending>0,unknown,closed}),async close(){closing=true;revokeCurrent();await Promise.allSettled([...inflight]);await Promise.allSettled([...revocations]);closed=true;return {ownerId:'settings',persisted:!unknown,dirty:false,busy:false,confirmed:!unknown,unknown};}};
}
