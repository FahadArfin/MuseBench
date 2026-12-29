// Closed synthetic CLI fixture. Actual Customize owns normalization, reviews,
// revisions and configuration semantics. No executable/process/provider is used.
import path from 'node:path';
import {createCustomize} from '../../electron/customize.mjs';
import {createExtensionReview} from '../runtime/extension-review.mjs';
const fail=()=>Error('Closed native Tools fixture operation unavailable.');
const object=value=>value&&typeof value==='object'&&!Array.isArray(value);
const id=value=>typeof value==='string'&&/^[A-Za-z0-9][\w:./-]{0,199}$/.test(value)&&!value.includes('..');
const PACKAGE='plugins/cache/native-tools-fixture';
export function createNativeToolsFixture({stores,controller,fixtureRoot,dataDir,createCustomizeOwner=createCustomize,createReviewOwner=createExtensionReview}){
 if(typeof stores?.read!=='function'||typeof stores?.compareAndSwap!=='function'||typeof stores?.package!=='function'||typeof controller?.getState!=='function'||!path.isAbsolute(fixtureRoot)||!path.isAbsolute(dataDir))throw fail();
 let closing=false,unknown=false;const pending=new Set();let closePromise;
 const held=stores;
 const checked=async(method,args)=>{try{return await held[method](...args);}catch(error){if(error?.code==='unknown')unknown=true;throw error;}};
 stores={read:(...args)=>checked('read',args),compareAndSwap:(...args)=>checked('compareAndSwap',args),writeSettings:(...args)=>checked('writeSettings',args),package:(...args)=>checked('package',args),hookPresets:held.hookPresets};
 const executable=path.join(fixtureRoot,'closed-tools-fixture.exe');
 const environment={USERPROFILE:fixtureRoot,HOME:fixtureRoot};
 // Only user/bundled synthetic Tools are offered. Project instructions/trust
 // remain owned by the Code service and are not granted by this fixture.
 const getState=()=>({...controller.getState(),activeProject:undefined,runtime:{...controller.getState().runtime,binary:executable}});
 async function load(store){const raw=await stores.read(store);let value;try{value=JSON.parse(raw);}catch{throw fail();}return{raw,value};}
 async function skillInventory(){const result=await load('skills'),doc=result.value;if(!object(doc)||doc.schemaVersion!==1||!Array.isArray(doc.skills)||doc.skills.length>200||new Set(doc.skills.map(row=>row?.id)).size!==doc.skills.length||doc.skills.some(row=>!object(row)||!id(row.id)||!['user','bundled'].includes(row.scope)||!['on','off','user-only'].includes(row.activation)))throw fail();return result;}
 async function pluginInventory(){const result=await load('inventory'),doc=result.value;if(!object(doc)||!object(doc.plugins)||Object.keys(doc.plugins).length>1)throw fail();for(const [key,row]of Object.entries(doc.plugins))if(key!=='fixture-tools'||!object(row)||row.id!==key||row.cache_path!==PACKAGE||typeof row.enabled!=='boolean')throw fail();return result;}
 async function pluginList(){const {value}=await pluginInventory(),records=await stores.package(PACKAGE),manifest=records.find(row=>row.name==='plugin.json'&&row.kind==='file');if(!manifest)throw fail();let plugin;try{plugin=JSON.parse(Buffer.from(manifest.data,'base64').toString('utf8'));}catch{throw fail();}if(!object(plugin)||plugin.id!=='fixture-tools'||!object(plugin.capabilities))throw fail();return{plugins:Object.values(value.plugins).map(record=>({record,plugin,valid:true,active:record.enabled===true}))};}
 async function run(binary,args,options){
  if(binary!==executable||options?.shell!==false||options.signal?.aborted||!Array.isArray(args))throw fail();
  let result;
  if(JSON.stringify(args)==='["skills","list","--json"]')result={skills:(await skillInventory()).value.skills};
  else if(JSON.stringify(args)==='["plugins","list","--json"]')result=await pluginList();
  else if(args.length===6&&args[0]==='skills'&&['enable','disable','user-only'].includes(args[1])&&args[3]==='--scope'&&args[5]==='--json'){
   const {raw,value}=await skillInventory(),row=value.skills.find(row=>row.id===args[2]);if(!row||(row.scope==='bundled'?'built-in':row.scope)!==args[4])throw fail();
   row.activation={enable:'on',disable:'off','user-only':'user-only'}[args[1]];await stores.compareAndSwap('skills',raw,JSON.stringify(value,null,2)+'\n');result={updated:row.id};
  }else if(args.length===4&&args[0]==='plugins'&&['enable','disable'].includes(args[1])&&args[2]==='fixture-tools'&&args[3]==='--json'){
   const {raw,value}=await pluginInventory();if(!value.plugins['fixture-tools'])throw fail();await pluginList();value.plugins['fixture-tools'].enabled=args[1]==='enable';await stores.compareAndSwap('inventory',raw,JSON.stringify(value,null,2)+'\n');result={updated:'fixture-tools'};
  }else throw fail();
  return{stdout:JSON.stringify(result)};
 }
 const review=createReviewOwner({dataDir,profile:fixtureRoot,platform:'win32',environment,storeIO:stores});
 const source=createCustomizeOwner({getState,environment,dataDir,platform:'win32',storeIO:stores,review,run});
 function admit(command){
  if(!object(command))throw fail();
  if(command.type==='refresh'&&Object.keys(command).length===1)return;
  if(command.type==='skillActivation'&&Object.keys(command).every(key=>['type','id','activation'].includes(key))&&id(command.id)&&['on','off','user-only'].includes(command.activation))return;
  if(command.type==='pluginAction'&&Object.keys(command).every(key=>['type','id','action','revision','reviewed'].includes(key))&&command.id==='fixture-tools'&&['enable','disable'].includes(command.action)&&command.reviewed===true&&typeof command.revision==='string')return;
  if(command.type==='serverAction'&&Object.keys(command).every(key=>['type','name','action','revision','reviewed'].includes(key))&&id(command.name)&&['enable','disable','review'].includes(command.action)&&command.reviewed===true&&typeof command.revision==='string')return;
  throw fail();
 }
 return Object.freeze({
  dispatch(command){if(closing||unknown)return Promise.reject(fail());try{admit(command);}catch(error){return Promise.reject(error);}
   const operation=(async()=>{try{return await source.dispatch(command);}catch(error){if(error?.code==='unknown')unknown=true;throw error;}})();pending.add(operation);void operation.finally(()=>pending.delete(operation)).catch(()=>{});return operation;
  },
  status:()=>({busy:pending.size>0,unknown,closed:closing}),
  close(){return closePromise??=(async()=>{closing=true;await Promise.allSettled([...pending]);await source.close();return{ownerId:'tools-source',persisted:!unknown,dirty:false,busy:false,confirmed:!unknown,unknown};})();},
 });
}
