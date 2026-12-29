// This factory is only for the inherited, disposable Rust fixture owner. It
// never reads installed profiles, production protection keys or remote servers.
import {mkdir,lstat,realpath,readdir,readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {randomBytes,createCipheriv,createDecipheriv} from 'node:crypto';
import {createSitesService} from '../sites/index.mjs';
import {createSpacesClient} from '../spaces/client.mjs';
import {createSpacesHub} from '../spaces/hub.mjs';
import {createMobileHost} from '../../electron/mobile-host.mjs';
import {createSitesAdapter} from './sites-adapter.mjs';
import {createSpacesAdapter} from './spaces-adapter.mjs';
import {createMobileAdapter} from './mobile-adapter.mjs';
import {createRetainedServicesHostEndpoint} from './retained-services-host-endpoint.mjs';
import {createSnapshotAdmission} from '../migration/quiescence.mjs';

async function safeTree(file){
 let info;try{info=await lstat(file);}catch(e){if(e.code==='ENOENT')return;throw e;}
 if(info.isSymbolicLink()||!info.isDirectory()&&(!info.isFile()||info.nlink!==1))throw Error('Unsafe retained fixture path.');
 if(info.isDirectory())for(const child of await readdir(file))await safeTree(path.join(file,child));
}
async function checkedParents(file){let current=path.parse(file).root;for(const segment of path.relative(current,file).split(path.sep)){current=path.join(current,segment);const info=await lstat(current);if(info.isSymbolicLink())throw Error('Fixture links forbidden.');}}
export async function openFixtureRetainedServices({fixtureRoot,dataDir,generation,controller,ownerCapability}){
 if(!path.isAbsolute(fixtureRoot??'')||!path.isAbsolute(dataDir??'')||!controller?.getState||typeof ownerCapability!=='string')throw Error('Owned retained fixture required.');
 await checkedParents(dataDir);const root=await realpath(fixtureRoot),dir=await realpath(dataDir),parts=path.relative(root,dir).split(path.sep);
 if(root!==path.resolve(fixtureRoot)||dir!==path.resolve(dataDir)||parts.length!==2||parts[0]!=='profiles'||!parts[1]||parts[1]==='..')throw Error('Disposable profile required.');
 await safeTree(path.join(root,'.musebench-rust-pilot-fixture.json'));await safeTree(path.join(dir,'.rust-host-owner.json'));
 const marker=JSON.parse(await readFile(path.join(root,'.musebench-rust-pilot-fixture.json'),'utf8')),owner=JSON.parse(await readFile(path.join(dir,'.rust-host-owner.json'),'utf8'));
 if(marker.schemaVersion!==1||marker.purpose!=='MuseBench disposable Rust migration fixture'||marker.seed!==20261105||owner.schemaVersion!==1||owner.capability!==ownerCapability||owner.generation!==generation||owner.dataDir!==dir||owner.pid!==process.pid)throw Error('Inherited fixture owner mismatch.');
 const store=path.join(dir,'retained');await safeTree(store);await mkdir(store,{recursive:true});
 // Disposable fixture encryption only. The random fixture key stays in this
 // owned directory and is never represented as a production keyring grant.
 const keyFile=path.join(store,'fixture-protection.key');let key;try{key=await readFile(keyFile);}catch(e){if(e.code!=='ENOENT')throw e;key=randomBytes(32);await writeFile(keyFile,key,{flag:'wx',mode:0o600});}if(key.length!==32)throw Error('Invalid fixture protection.');
 const encrypt=text=>{const iv=randomBytes(12),cipher=createCipheriv('aes-256-gcm',key,iv),body=Buffer.concat([cipher.update(text,'utf8'),cipher.final()]);return Buffer.concat([iv,cipher.getAuthTag(),body]);};
 const decrypt=bytes=>{const cipher=createDecipheriv('aes-256-gcm',key,bytes.subarray(0,12));cipher.setAuthTag(bytes.subarray(12,28));return Buffer.concat([cipher.update(bytes.subarray(28)),cipher.final()]).toString('utf8');};
 const portFile=path.join(store,'spaces-port.json');let port=0;try{port=JSON.parse(await readFile(portFile,'utf8')).port;if(!Number.isInteger(port)||port<1||port>65535)throw Error('Invalid owned hub port.');}catch(e){if(e.code!=='ENOENT')throw e;}
 let hub,opening,closing=false,sourceSites,sourceSpaces,sourceMobile,endpoint;
 const getLocalHub=async()=>{
  if(closing)throw Error('Fixture closing.');
  if(hub)return hub;
  return opening??=(async()=>{const owned=await createSpacesHub({dataDir:path.join(store,'spaces-hub'),host:'127.0.0.1',port});try{await writeFile(portFile,JSON.stringify({port:Number(new URL(owned.url).port)}),{mode:0o600});hub=owned;return hub;}catch(e){await owned.close();throw e;}})();
 };
 const fetcher=(url,options)=>{if(closing||!hub||url!==hub.url+'/v1'||options.redirect!=='error')throw Error('Only the owned fixture loopback hub is available.');return fetch(url,options);};
 const drain=async()=>{await Promise.allSettled([spacesTail,mobileTail]);};let spacesTail=Promise.resolve(),mobileTail=Promise.resolve();
 const spacesAdmission=createSnapshotAdmission({storeId:'spaces-connections',drain,inspect:()=>({childrenStopped:true,gcPaused:true,unknownWork:endpoint?.shutdownState().unknown??false})});
 const mobileAdmission=createSnapshotAdmission({storeId:'mobile-pairing',drain,inspect:()=>({childrenStopped:!sourceMobile?.isBusy(),gcPaused:true,unknownWork:endpoint?.shutdownState().unknown??false})});
 const hubAdmission=createSnapshotAdmission({storeId:'spaces-hub',drain:async request=>{await drain();if(hub){hubReceipt=await hub.snapshotOwner.prepareSnapshot(request);}},inspect:()=>({childrenStopped:true,gcPaused:true,unknownWork:hubReceipt?.unknownWork??false}),resume:async()=>{if(hubReceipt){await hub.snapshotOwner.releaseSnapshot(hubReceipt);hubReceipt=null;}}});let hubReceipt;
 try{
  sourceSites=await createSitesService({dataDir:path.join(store,'sites'),encrypt,decrypt,providerFactory:()=>Object.freeze({})});
  sourceSpaces=await createSpacesClient({dataDir:path.join(store,'spaces'),encrypt,decrypt,getLocalHub:async()=>{hubAdmission.assertAdmission();return getLocalHub();},fetcher});
  const originalSpacesDispatch=sourceSpaces.dispatch;sourceSpaces.dispatch=value=>{spacesAdmission.assertAdmission();hubAdmission.assertAdmission();spacesTail=originalSpacesDispatch(value);return spacesTail;};
  sourceMobile=await createMobileHost({dataDir:path.join(store,'mobile'),protection:{isEncryptionAvailable:()=>true,encryptString:encrypt,decryptString:decrypt},service:{command:async()=>{throw Error('Fixture companion commands unavailable.');}}});
  const originalMobileCommand=sourceMobile.command;sourceMobile.command=value=>{mobileAdmission.assertAdmission();mobileTail=originalMobileCommand(value);return mobileTail;};
  const sites=createSitesAdapter({service:sourceSites}),spaces=createSpacesAdapter({service:sourceSpaces,allowExternal:true}),mobile=createMobileAdapter({host:sourceMobile});
  endpoint=createRetainedServicesHostEndpoint({sites,spaces,mobile,generation,getScope:()=>controller.getState().activeProject?.id??'fixture-project-unselected',snapshotOwners:[...sourceSites.snapshotOwners,spacesAdmission.snapshotOwner,mobileAdmission.snapshotOwner,hubAdmission.snapshotOwner],closeOwners:async()=>{closing=true;await opening;await hub?.close();key.fill(0);}});
  return{...endpoint,fixtureStatus:()=>({hubRunning:!!hub&&!closing,remoteRequestsAllowed:false,mobileHostingAllowed:false})};
 }catch(error){closing=true;await Promise.allSettled([sourceSites?.close(),sourceSpaces?.close(),sourceMobile?.close(),hub?.close()]);key.fill(0);throw error;}
}

