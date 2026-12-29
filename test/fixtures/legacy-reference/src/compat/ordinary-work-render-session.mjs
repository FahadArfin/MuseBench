// Private source owner. The caller must retain the native session lease and
// the original package/profile owner until close() has drained this service.
import path from 'node:path';
import {readdir,lstat,realpath} from 'node:fs/promises';
import {isDeepStrictEqual} from 'node:util';
import {randomUUID} from 'node:crypto';
import {createWorkJobQueue} from '../work/jobs.mjs';
import {compileWorkRenderPlan} from '../shared/work-render-plan.mjs';
import {createWorkRenderIntegration} from './work-render-integration.mjs';
import {supportsSavedRender} from './ordinary-work-render-format.mjs';
import {createRenderSessionMarker} from './work-private-stage.mjs';

const fail=message=>{throw Error(message);};
const same=(a,b)=>path.resolve(a).toLowerCase()===path.resolve(b).toLowerCase();
async function ownedDirectory(root,name){
 const dir=path.join(root,name),st=await lstat(dir);
 if(!st.isDirectory()||st.isSymbolicLink()||!same(await realpath(dir),dir))fail('Render session directory changed.');
 return dir;
}

/** The injected authority is created by the original native source owner. It
 * resolves only the selected saved revision and its managed original assets;
 * page requests never supply paths, runtime programs, or this authority. */
export async function openOrdinaryWorkRenderSession({generation,sessionDirectory,authority,runtimeLoader,createIntegration=createWorkRenderIntegration}={}){
 if(typeof generation!=='string'||!generation||!path.isAbsolute(sessionDirectory??'')||!authority||typeof authority.assertCurrent!=='function'||typeof authority.readSaved!=='function'||typeof authority.resolveAsset!=='function'||typeof runtimeLoader!=='function')fail('Render owner unavailable.');
 await authority.assertCurrent();
 const st=await lstat(sessionDirectory);if(!st.isDirectory()||st.isSymbolicLink()||!same(await realpath(sessionDirectory),sessionDirectory))fail('Render session unavailable.');
 const stagingRoot=await ownedDirectory(sessionDirectory,'staging'),artifactRoot=await ownedDirectory(sessionDirectory,'artifacts'),jobRoot=await ownedDirectory(sessionDirectory,'jobs');
 for(const dir of [stagingRoot,artifactRoot,jobRoot])if((await readdir(dir)).length)fail('Render session must be fresh.');
 await createRenderSessionMarker(sessionDirectory);
 await authority.assertCurrent();
 let integration,jobs,closing=false,closed=false,started=false,starting=false,owner,active,scope,closePromise;const pending=new Set(),outputs=new Set();
 const current=async()=>{if(closing||closed)fail('Render owner closed.');await authority.assertCurrent();};
 const tracked=fn=>{if(closing||closed)return Promise.reject(Error('Render owner closed.'));const p=Promise.resolve().then(fn);pending.add(p);p.finally(()=>pending.delete(p)).catch(()=>{});return p;};
 const read=async()=>{await current();const saved=await authority.readSaved(scope.itemId,scope.revision);await current();if(saved?.recovered||saved?.revision!==scope.revision||saved.document?.id!==scope.itemId||saved.document?.revision!==scope.revision||!isDeepStrictEqual(saved.document,scope.document))fail('Saved render revision changed.');return saved;};
 async function resolveOriginal({itemId,assetId,hash}){
  await read();
  const asset=scope.document.assets.find(a=>a.id===assetId&&a.hash===hash);
  if(itemId!==scope.itemId||!asset)fail('Asset outside saved revision.');
  const value=await authority.resolveAsset({itemId,revision:scope.revision,asset:structuredClone(asset)});
  await read();
  if(!value||!isDeepStrictEqual(value.record,asset)||typeof value.filePath!=='string'||!path.isAbsolute(value.filePath))fail('Managed asset identity changed.');
  return {record:structuredClone(asset),filePath:value.filePath};
 }
 const assets={
  resolveOriginal,
  async describe(ref){return (await resolveOriginal(ref)).record;},
  async resolve(ref){return (await resolveOriginal(ref)).filePath;},
 };
 try{
  // readWorkDocument is the existing renderer's frozen-source recheck.
  const work={async readWorkDocument(itemId,{revision}={}){if(!scope||itemId!==scope.itemId||revision!==scope.revision)fail('Saved render scope changed.');return read();}};
  integration=await createIntegration({work,generation,stagingRoot,artifactRoot,runtimeLoader});
  jobs=createWorkJobQueue({rootDir:jobRoot,runners:{export:request=>integration.studioHooks.run(request)}});
  await jobs.initialize();integration.studioHooks.bind({assets,jobs});await current();
 }catch(error){await integration?.close().catch(()=>{});await jobs?.close().catch(()=>{});throw error;}
 const service={
  // Qualification is asynchronous in the retained integration. An unavailable
  // result before dispatch may be retried; no job is created in that case.
  start({itemId,revision,format='mp4',settings={}}){if(starting||started)return Promise.reject(Error('Render request unavailable.'));starting=true;const operation=tracked(async()=>{
   await current();if(started||typeof itemId!=='string'||!itemId||!Number.isSafeInteger(revision)||revision<0)fail('Render request unavailable.');
   try{const caps=['pdf','png','jpeg','webp'].includes(format)?(integration.requireRuntime(),null):integration.requireMedia();if(caps?.[format]===false)throw Object.assign(Error('The verified media encoder is unavailable.'),{code:'unavailable'});}catch(error){if(error?.code==='unavailable')throw Object.assign(Error(error.message),{code:'not-started'});throw error;}const saved=await authority.readSaved(itemId,revision);await current();
   if(saved?.recovered||saved?.revision!==revision||saved.document?.id!==itemId||saved.document?.revision!==revision||!supportsSavedRender(saved.document.kind,format)||!Array.isArray(saved.document.assets))fail('Saved render revision unavailable.');
   const document=structuredClone(saved.document);
   if(document.kind==='video')compileWorkRenderPlan(document,settings);
   if(document.kind==='motion')(await import('../../electron/work-motion-export.mjs')).compileMotionExportPlan(document,{...settings,format});
   scope={itemId,revision,document};await read();started=true;
   owner=Object.freeze({ownerId:`ordinary-render-${randomUUID()}`});
   const destination=await integration.studioHooks.destination({document,format});await read();
   try{const result=await integration.dispatch(owner,{type:'export'},async()=>({job:await jobs.create({itemId,revision,kind:'export',format,document,settings,destinationPath:destination.filePath,remote:true})}));active=result.job;return {jobId:active.id,itemId,revision,state:active.state};}
   catch(error){integration.revokeOwner(owner.ownerId);throw error;}
  });return operation.finally(()=>{starting=false;});},
  status(){return tracked(async()=>{await current();if(!active)fail('No render job.');const job=await jobs.get(active.id);await read();return job;});},
  cancel(){return tracked(async()=>{await current();if(!active)fail('No render job.');return jobs.cancel(active.id);});},
  output(){return tracked(async()=>{await current();if(!active)fail('No render job.');await read();const result=await integration.acquireOwnedOutput({ownerId:owner.ownerId,generation,itemId:scope.itemId,sourceRevision:scope.revision},active.id);try{await read();outputs.add(result.file);return result;}catch(error){await result.file.close();throw error;}});},
  async drain(){if(!active)return;await jobs.waitForIdle();},
  close(){return closePromise??=(async()=>{closing=true;await Promise.allSettled([...pending]);if(owner)integration.revokeOwner(owner.ownerId);await integration.close();await jobs.close();await Promise.all([...outputs].map(file=>file.close()));outputs.clear();closed=true;})();},
 };
 return service;
}
