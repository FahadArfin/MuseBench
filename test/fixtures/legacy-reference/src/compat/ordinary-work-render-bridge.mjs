// Host-private bridge for one native-leased render session. No page supplies
// directories, renderer executables, settings, or source asset paths.
import path from 'node:path';
import {lstat,realpath} from 'node:fs/promises';
import {randomUUID} from 'node:crypto';
import {openOrdinaryWorkRenderSession} from './ordinary-work-render-session.mjs';
import {loadWorkRenderRuntimeConfig} from './work-render-runtime-config.mjs';
const MAX_OUTPUT=512*1024*1024, CHUNK=32768;
const same=(a,b)=>path.resolve(a).toLowerCase()===path.resolve(b).toLowerCase();
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).sort().join(',')===[...keys].sort().join(',');
const fail=code=>Object.assign(Error('Saved render unavailable.'),{code});
export function createOrdinaryWorkRenderBridge({dataDir,generation,assertCurrent,reader,runtimeLoader=loadWorkRenderRuntimeConfig,openSession=openOrdinaryWorkRenderSession}={}){
 if(!path.isAbsolute(dataDir??'')||typeof generation!=='string'||typeof assertCurrent!=='function'||typeof reader?.renderAuthority!=='function')throw fail('unavailable');
 let active=null,busy=false,closed=false,pending=null;
 const check=async a=>{if(closed||active!==a)throw fail('unavailable');await assertCurrent();await a.authority.assertCurrent();if(active!==a)throw fail('unavailable');};
 const shape=(a,job)=>{const state=job?.uncertainOutcome||job?.persistenceError?'unknown':job?.state;if(!['queued','running','cancelling','completed','failed','cancelled','interrupted','unknown'].includes(state)||typeof job.progress!=='number'||!Number.isFinite(job.progress)||job.progress<0||job.progress>1)throw fail('unknown');return {renderId:a.id,state,progress:job.progress};};
 async function start(p){
  if(!(exact(p,['itemId','libraryRevision','documentRevision','sessionDirectory'])||['gif','pdf','png','jpeg','webp'].includes(p?.format)&&exact(p,['itemId','libraryRevision','documentRevision','sessionDirectory','format']))||typeof p.itemId!=='string'||typeof p.libraryRevision!=='string'||!Number.isSafeInteger(p.documentRevision)||p.documentRevision<0||typeof p.sessionDirectory!=='string'||!path.isAbsolute(p.sessionDirectory)||!/^render-[a-f0-9]{32}$/.test(path.basename(p.sessionDirectory)))throw fail('rejected');
  const identity=JSON.stringify([p.itemId,p.libraryRevision,p.documentRevision,p.format??'mp4',path.resolve(p.sessionDirectory).toLowerCase()]);let a=active;
  if(a&&a.identity!==identity||a?.jobId||a?.unknown||a?.unavailable)throw fail('rejected');
  if(!a){
   await assertCurrent();
   const st=await lstat(p.sessionDirectory),canonical=await realpath(p.sessionDirectory);
   if(!st.isDirectory()||st.isSymbolicLink()||!same(path.dirname(canonical),dataDir)||path.basename(canonical)!==path.basename(p.sessionDirectory))throw fail('rejected');
   const authority=await reader.renderAuthority(p);
   const format=p.format??'mp4';
   const session=await openSession({
    generation,sessionDirectory:canonical,authority,
    runtimeLoader:options=>runtimeLoader({...options,preferNativePdf:format==='pdf',includeMedia:format==='mp4'||format==='gif'}),
   });
   a={id:randomUUID(),identity,authority,session,jobId:null,offset:0,output:null};
   active=a;
  }
  const receipt=state=>({renderId:a.id,jobId:null,itemId:p.itemId,libraryRevision:p.libraryRevision,documentRevision:p.documentRevision,state});
  let job;try{await check(a);job=await a.session.start({itemId:p.itemId,revision:p.documentRevision,format:p.format??'mp4',settings:p.format==='jpeg'?{background:'#ffffff'}:{}});await check(a);}catch(e){if(e?.code==='not-started'){try{await check(a);const state=/pending/i.test(e.message)?'preparing':'unavailable';if(state==='unavailable')a.unavailable=true;return receipt(state);}catch{}}a.unknown=true;return receipt('unknown');}
  if(typeof job.jobId!=='string'||job.itemId!==p.itemId||job.revision!==p.documentRevision||!['queued','running'].includes(job.state)){a.unknown=true;return receipt('unknown');}a.jobId=job.jobId;return {renderId:a.id,jobId:job.jobId,itemId:p.itemId,libraryRevision:p.libraryRevision,documentRevision:p.documentRevision,state:job.state};
 }
 async function execute(kind,p){
  if(kind==='start')return await start(p);if(!p||!active||p.renderId!==active.id)throw fail('rejected');const a=active;
   if(kind==='close'&&exact(p,['renderId'])){let complete=false;try{if(a.output&&a.offset===a.output.totalBytes){await check(a);const st=await a.output.file.stat({bigint:true});if(st.ino!==a.output.stat.ino||st.size!==a.output.stat.size||st.mtimeNs!==a.output.stat.mtimeNs||st.ctimeNs!==a.output.stat.ctimeNs)throw fail('unknown');complete=true;}}catch{}finally{await a.session.close();active=null;}return {renderId:a.id,released:true,complete};}
   await check(a);
   if(kind==='status'&&exact(p,['renderId'])){if(!a.jobId)throw fail('unavailable');return shape(a,await a.session.status());}
   if(kind==='cancel'&&exact(p,['renderId'])){if(!a.jobId)throw fail('unavailable');return shape(a,await a.session.cancel());}
   if(kind==='output'&&exact(p,['renderId'])){if(!a.jobId||a.output)throw fail('rejected');const value=await a.session.output();const st=await value.file.stat({bigint:true});if(!st.isFile()||st.nlink!==1n||!Number.isSafeInteger(value.totalBytes)||value.totalBytes<1||value.totalBytes>MAX_OUTPUT||st.size!==BigInt(value.totalBytes)||!/^[a-f0-9]{64}$/.test(value.sha256??'')){await value.file.close();throw fail('unknown');}await check(a);a.output={...value,stat:st};return {renderId:a.id,totalBytes:value.totalBytes,sha256:value.sha256};}
   if(kind==='chunk'&&exact(p,['renderId','offset'])){const out=a.output;if(!out||!Number.isSafeInteger(p.offset)||p.offset!==a.offset||p.offset>=out.totalBytes)throw fail('rejected');const verify=async()=>{await check(a);const s=await out.file.stat({bigint:true});if(!s.isFile()||s.nlink!==1n||s.ino!==out.stat.ino||s.size!==out.stat.size||s.mtimeNs!==out.stat.mtimeNs||s.ctimeNs!==out.stat.ctimeNs)throw fail('unknown');};await verify();const bytes=Buffer.alloc(Math.min(CHUNK,out.totalBytes-a.offset)),n=(await out.file.read(bytes,0,bytes.length,a.offset)).bytesRead;if(n!==bytes.length)throw fail('unknown');await verify();const offset=a.offset;a.offset+=n;return {renderId:a.id,offset,data:bytes.toString('base64'),nextOffset:a.offset===out.totalBytes?null:a.offset};}
   throw fail('rejected');
 }
 function request(kind,p){if(closed||busy)return Promise.reject(fail('unavailable'));busy=true;const operation=execute(kind,p).catch(error=>{if(active?.jobId&&error?.code!=='rejected')throw fail('unknown');throw error;});pending=operation;return operation.finally(()=>{if(pending===operation)pending=null;busy=false;});}
 return Object.freeze({request,async close(){if(closed)return;closed=true;await pending?.catch(()=>{});const a=active;active=null;if(a)await a.session.close();}});
}
