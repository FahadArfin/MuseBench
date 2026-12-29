import {randomBytes,randomUUID,createHash} from 'node:crypto';
import {mkdir,lstat,realpath,readFile,writeFile,unlink} from 'node:fs/promises';
import path from 'node:path';
import {createJobSpawner} from '../runtime/windows-job.mjs';
const fault=(code,message)=>Object.assign(Error(message),{code});
const sha=value=>createHash('sha256').update(value).digest('hex');
const marker='MUSEBENCH_DISPOSABLE_WORK_RENDER_FIXTURE_V1\n';
async function ordinaryDirectory(directory){
 let cursor=path.parse(directory).root;for(const part of path.relative(cursor,directory).split(path.sep).filter(Boolean)){cursor=path.join(cursor,part);const info=await lstat(cursor);if(info.isSymbolicLink()||!info.isDirectory())throw Error('Presenter directory links or replacements are forbidden.');}
 if(path.resolve(await realpath(directory))!==path.resolve(directory))throw Error('Presenter directory identity changed.');return lstat(directory);
}
const sameDirectory=(a,b)=>a.dev===b.dev&&a.ino===b.ino&&a.birthtimeMs===b.birthtimeMs;


/** Fixed persistent source presenter process. This private host owns the Windows
 * Job, profile and authenticated finite channel through normal exit. Never a
 * renderer launch API, render-job completion or generic script transport. */
export function createWorkPresenterHost({stagingRoot,electronPath,helperPath,entryPath,spawnOwned,resolveAsset,timeoutMs=15000}){
 if(![stagingRoot,electronPath,helperPath,entryPath].every(value=>typeof value==='string'&&path.isAbsolute(value))||path.basename(entryPath)!=='work-presenter-fixture-main.mjs'||!Number.isSafeInteger(timeoutMs)||timeoutMs<1||timeoutMs>60000)throw Error('Fixed owned presenter runtime required.');
 const launch=spawnOwned??createJobSpawner({helperPath,duplex:true}),token=randomBytes(32).toString('hex'),pending=new Map();
 let child=null,starting=null,closing=null,closed=false,unknown=false,sequence=0,queuedBytes=0,exited=false,resolveExit,privateRoot=null,privateProfile=null,baseIdentity=null,rootIdentity=null,profileIdentity=null;
 const exit=new Promise(resolve=>{resolveExit=resolve;});
 const check=()=>{if(unknown)throw fault('unknown','Presenter process outcome is unknown; never replay.');if(closing||closed)throw fault('revoked','Presenter process is closing or revoked.');};
 const fail=error=>{unknown=true;for(const value of pending.values()){clearTimeout(value.timer);value.reject(fault('unknown','Owned presenter channel failed; never replay.'));}pending.clear();queuedBytes=0;};
 async function verifyOwned(){
  if(!privateRoot||path.dirname(privateRoot)!==stagingRoot||!sameDirectory(baseIdentity,await ordinaryDirectory(stagingRoot))||!sameDirectory(rootIdentity,await ordinaryDirectory(privateRoot))||!sameDirectory(profileIdentity,await ordinaryDirectory(privateProfile)))throw fault('unknown','Owned presenter staging identity changed.');
  for(const [file,value]of [[path.join(privateRoot,'.work-render-disposable'),marker],[path.join(privateProfile,'.work-presenter-profile'),token]]){const info=await lstat(file);if(!info.isFile()||info.isSymbolicLink()||info.nlink!==1||await readFile(file,'utf8')!==value)throw fault('unknown','Owned presenter marker changed.');}
 }
 async function start(){
  if(starting)return starting;
  return starting=(async()=>{
   baseIdentity=await ordinaryDirectory(stagingRoot);
   privateRoot=path.join(stagingRoot,`.work-presenter-root-${randomBytes(16).toString('hex')}`);await mkdir(privateRoot);await writeFile(path.join(privateRoot,'.work-render-disposable'),marker,{flag:'wx',mode:0o600});
   privateProfile=path.join(privateRoot,`.work-presenter-profile-${randomBytes(16).toString('hex')}`);await mkdir(privateProfile);await writeFile(path.join(privateProfile,'.work-presenter-profile'),token,{flag:'wx',mode:0o600});rootIdentity=await ordinaryDirectory(privateRoot);profileIdentity=await ordinaryDirectory(privateProfile);await verifyOwned();
   const env={...process.env,MUSEBENCH_PRESENTER_ROOT:privateRoot,MUSEBENCH_PRESENTER_PROFILE:privateProfile,MUSEBENCH_PRESENTER_TOKEN:token};delete env.ELECTRON_RUN_AS_NODE;
   if(closed)return;
   child=launch(electronPath,[entryPath],{cwd:path.dirname(entryPath),env});
   if(!child?.isSupervised||!child.stdin)throw fault('unknown','Presenter requires a supervised duplex owner.');
   let buffer='',received=0;const decoder=new TextDecoder('utf-8',{fatal:true});
   child.stdout.on('data',chunk=>{try{
    received+=chunk.length;if(received>8*1024*1024)throw Error('Presenter response budget exceeded.');buffer+=decoder.decode(chunk,{stream:true});
    let at;while((at=buffer.indexOf('\n'))>=0){const text=buffer.slice(0,at);buffer=buffer.slice(at+1);if(Buffer.byteLength(text)>1024*1024)throw Error('Presenter response frame exceeded.');const frame=JSON.parse(text),entry=pending.get(frame.id);
     if(!entry||frame.token!==token||Object.keys(frame).length!==3||(!Object.hasOwn(frame,'result')&&!Object.hasOwn(frame,'error')))throw Error('Foreign presenter receipt.');pending.delete(frame.id);queuedBytes-=entry.bytes;clearTimeout(entry.timer);if(frame.error)entry.reject(fault(frame.error.code??'rejected',frame.error.message??'Presenter command rejected.'));else entry.resolve(frame.result);
    }
    if(!pending.size)received=0;
   }catch(error){fail(error);}});
   child.stderr.on('data',()=>{});child.on('error',fail);child.once('close',()=>{exited=true;resolveExit();if(!closing)fail(Error('Presenter exited unexpectedly.'));});
  })();
 }
 async function send(action,params={},duringClose=false){
  if(!duringClose)check();await start();if(!duringClose)check();
  const id=String(++sequence),raw=JSON.stringify({id,token,action,params})+'\n',bytes=Buffer.byteLength(raw);
  if(bytes>1024*1024||pending.size>=32||queuedBytes+bytes>8*1024*1024)throw fault('rejected','Presenter channel budget exceeded.');
  child.beginOperation?.();queuedBytes+=bytes;
  let resolve,reject;const completion=new Promise((ok,fail)=>{resolve=ok;reject=fail;});
  const timer=setTimeout(()=>{if(!pending.has(id))return;fail(Error('Presenter receipt deadline elapsed.'));},timeoutMs);pending.set(id,{resolve,reject,timer,bytes,completion});
  child.stdin.write(raw,error=>{if(error)fail(error);});return completion;
 }
 async function revoke(){
  if(closing)return closing;closed=true;
  return closing=(async()=>{
   if(!starting)return;
   await starting;
   if(!child)return;
   try{
    if(pending.size)await Promise.allSettled([...pending.values()].map(value=>value.completion));if(unknown)throw fault('unknown','Presenter pending operation outcome is unknown.');
    await send('shutdown',{},true);
    if(!exited)await new Promise((resolve,reject)=>{const timer=setTimeout(()=>reject(fault('unknown','Presenter normal exit was not confirmed.')),timeoutMs);exit.then(()=>{clearTimeout(timer);resolve();});});
    if(unknown||!child.cleanupConfirmed||child.rootExitCode!==0||child.ownershipFailure)throw fault('unknown','Presenter supervised normal close is unconfirmed.');
   }catch(error){unknown=true;await child?.stop?.();throw error;}
  })();
 }
 return Object.freeze({
  async displays(){return (await send('displays')).displays;},
  async open({current,displayId,index}){
   check();await start();check();const names=[],assets=[];
   try{
    const documentText=JSON.stringify(current.document);if(Buffer.byteLength(documentText)>8*1024*1024)throw fault('rejected','Presenter document exceeds 8 MiB.');
    // resolveAsset is supplied by the host factory, never a page callback.
    let total=0;for(const asset of current.document.assets.filter(value=>current.document.data.slides.some(slide=>slide.nodes.some(node=>node.type==='image'&&node.assetId===value.id)))){
     if(!resolveAsset)throw fault('unavailable','Owned presenter asset resolver unavailable.');const resolved=await resolveAsset(asset.id,current.document),bytes=Buffer.from(resolved.bytes);total+=bytes.length;
     if(total>128*1024*1024||bytes.length!==asset.bytes||resolved.mediaType!==asset.mediaType||sha(bytes)!==asset.hash)throw fault('rejected','Presenter asset budget or hash mismatch.');const name=`${randomUUID()}.presenter-asset`;names.push(name);await verifyOwned();await writeFile(path.join(privateRoot,name),bytes,{flag:'wx',mode:0o600});assets.push({id:asset.id,name,hash:asset.hash,bytes:bytes.length,mediaType:asset.mediaType});
    }
    const name=`${randomUUID()}.presenter-document`;names.push(name);await verifyOwned();await writeFile(path.join(privateRoot,name),documentText,{flag:'wx',mode:0o600});
    await verifyOwned();return await send('open',{context:{generation:current.generation,viewId:current.viewId,navigationEpoch:current.navigationEpoch,itemId:current.itemId,revision:current.revision,editSequence:current.editSequence,documentSha256:sha(documentText)},document:{name,bytes:Buffer.byteLength(documentText),sha256:sha(documentText)},assets,displayId,index});
   }finally{if(names.length){await verifyOwned();for(const name of names)await unlink(path.join(privateRoot,name));}}
  },
  slide:params=>send('slide',params),close:params=>send('close',params),revoke,
  state(){return {closing:!!closing,closed,unknown,pending:pending.size,cleanupConfirmed:exited&&child?.cleanupConfirmed===true&&child?.rootExitCode===0&&!unknown};},
 });
}
