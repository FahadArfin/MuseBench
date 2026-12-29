import {readFileSync, writeFileSync, renameSync, lstatSync, rmSync} from 'node:fs';
import {lstat,realpath} from 'node:fs/promises';
import path from 'node:path';
import {randomUUID} from 'node:crypto';
import {PREFERENCES_KEY} from '../ui/preferences.mjs';
import {createSettingsServiceAdapter} from './settings-service-adapter.mjs';
import {createSettingsHostEndpoint} from './settings-host-endpoint.mjs';

const name='settings-local-storage.json';
const inside=(root,child)=>{const relative=path.relative(root,child);return relative&&!relative.startsWith('..'+path.sep)&&relative!=='..'&&!path.isAbsolute(relative);};
const fixtureStoreParts=[
 ['directory','.config'],['directory','.config','muse'],['file','.config','muse','settings.json'],['file','.config','muse','settings.json.musebench-backup'],
 ['directory','.local'],['directory','.local','share'],['directory','.local','share','muse'],['directory','.local','share','muse','plugins'],
 ['file','.local','share','muse','plugins','installed.json'],['directory','.local','share','muse','plugins','cache'],
];
async function assertFixtureStores(root,dir){
 for(const {candidate,file} of [...fixtureStoreParts.map(([type,...parts])=>({candidate:path.join(root,...parts),file:type==='file'})),...['extension-reviews.json','hook-presets.json','hook-presets.json.lock','skill-imports.json'].map(name=>({candidate:path.join(dir,name),file:true}))]){
  let info;try{info=await lstat(candidate);}catch(error){if(error.code==='ENOENT')continue;throw error;}
  if(info.isSymbolicLink()||!inside(root,candidate)||await realpath(candidate)!==candidate||file&&(!info.isFile()||info.nlink!==1)||!file&&!info.isDirectory())throw Error('Settings fixture store path rejected.');
 }
}
function storageFor(dataDir){
 const file=path.join(dataDir,name);
 function check(){try{if(lstatSync(file).isSymbolicLink())throw Error('Settings fixture storage link rejected.');}catch(error){if(error.code!=='ENOENT')throw error;}}
 check();
 let values={};
 try{values=JSON.parse(readFileSync(file,'utf8'));}catch(error){if(error.code!=='ENOENT')throw error;}
 if(!values||Array.isArray(values)||typeof values!=='object'||Object.keys(values).some(key=>key!==PREFERENCES_KEY)||Object.hasOwn(values,PREFERENCES_KEY)&&typeof values[PREFERENCES_KEY]!=='string')throw Error('Invalid Settings fixture storage.');
 return {
  getItem(key){return key===PREFERENCES_KEY?values[key]??null:null;},
  setItem(key,value){
   if(key!==PREFERENCES_KEY||typeof value!=='string'||Buffer.byteLength(value)>16384)throw Error('Settings fixture storage key rejected.');
   check();const next={[PREFERENCES_KEY]:value},temp=path.join(dataDir,`.settings-local-storage-${randomUUID()}.tmp`);
   try{writeFileSync(temp,JSON.stringify(next),{flag:'wx',mode:0o600});renameSync(temp,file);values=next;}
   catch(error){rmSync(temp,{force:true});throw error;}
  },
 };
}
/** Source Settings adapter backed only by a caller-validated disposable profile. */
export async function openFixtureSettings({fixtureRoot,dataDir,generation,controller,nativePlatform}){
 if(typeof fixtureRoot!=='string'||!path.isAbsolute(fixtureRoot)||typeof dataDir!=='string'||!path.isAbsolute(dataDir)||!controller?.getState)throw Error('Explicit Settings fixture authority required.');
 const root=await realpath(fixtureRoot),dir=await realpath(dataDir);
 if(root!==path.resolve(fixtureRoot)||dir!==path.resolve(dataDir)||!inside(root,dir))throw Error('Settings fixture path outside disposable root.');
 await assertFixtureStores(root,dir);
 const storage=storageFor(dir);
 const getScope=()=>{
  const state=controller.getState(),scopeId=state.activeProject?.id;
  return {scopeId:typeof scopeId==='string'&&scopeId.length?scopeId:'fixture-project-unselected',generation,accountGeneration:0};
 };
 // Only the private inherited-pipe owner can inject native authority. Each
 // Tools operation still awaits an actual held-store availability receipt.
 const adapter=createSettingsServiceAdapter({getScope,storage,controller,...(nativePlatform?{customize:nativePlatform.customize,background:nativePlatform.background,notifications:nativePlatform.notifications}:{})});
 const endpoint=createSettingsHostEndpoint({adapter,generation});
 const off=controller.subscribe?.(()=>adapter.observeScope());
 let closing;
 return {...endpoint,request(value){return nativePlatform?nativePlatform.run(value,()=>endpoint.request(value)):endpoint.request(value);},shutdownState(){const source=endpoint.shutdownState(),platform=nativePlatform?.shutdownState();return{blocked:source.blocked||platform?.blocked===true,unknown:source.unknown||platform?.unknown===true};},close(){return closing??=(async()=>{off?.();return endpoint.close();})();}};
}
