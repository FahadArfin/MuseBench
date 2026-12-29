// Private inherited-host adapter. Never register these methods on a page bridge.
// register() is callable only by the authenticated native host registrar. Its
// object capability cannot be manufactured by deserializing a wire DTO.
import {AsyncLocalStorage} from 'node:async_hooks';
import {createHash, randomUUID} from 'node:crypto';
import {mkdir, open, readFile, lstat, realpath, unlink, rmdir} from 'node:fs/promises';
import path from 'node:path';

export const NATIVE_FILE_CHUNK_BYTES=32768;
const TYPES=Object.freeze({
  financeCsv:{bytes:16*1024*1024,extensions:['csv']},
  workAsset:{bytes:64*1024*1024,extensions:['png','jpg','jpeg','webp','mp4','mov','webm','wav','mp3','m4a']},
  workOffice:{bytes:32*1024*1024,extensions:['docx','pptx']},
  workPackage:{bytes:96*1024*1024,extensions:['musework']},
  codeImage:{bytes:8*1024*1024,extensions:['png','jpg','jpeg','webp']},
  codeConversation:{bytes:128*1024*1024,extensions:['json','zip','md','txt']},
});
const bindingKeys=['generation','ownerId','windowId','documentEpoch','sourceRevision','itemId'];
const fail=(message,code='rejected')=>{const e=Error(message);e.code=code;throw e;};
const id=value=>typeof value==='string'&&/^[a-zA-Z0-9_-]{1,128}$/.test(value);
function fields(value,keys) { if(!value||typeof value!=='object'||Array.isArray(value)||Object.keys(value).some(k=>!keys.includes(k))||keys.some(k=>!Object.hasOwn(value,k)))fail('Invalid native file fields.'); }
async function noLinks(file) {
  let current=path.parse(file).root;
  for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){
    current=path.join(current,part);const stat=await lstat(current);
    if(stat.isSymbolicLink())fail('Private staging cannot contain links.');
  }
}
export function validNativeFileName(name) {
  return typeof name==='string'&&Buffer.byteLength(name)<=240&&name.length>0&&name===path.basename(name)&&!/[\x00-\x1f<>:"/\\|?*]/u.test(name)&&!/[. ]$/.test(name)&&!/^\./.test(name)&&!/^(con|prn|aux|nul|com[0-9]|lpt[0-9])(?:\.|$)/i.test(name);
}

export async function createNativeFileTransfer({profileDir,generation,now=Date.now,acquireOwnedOutput,assertOrdinaryProfile}) {
  if(!path.isAbsolute(profileDir)||!id(generation))fail('Marked profile and generation required.');
  await noLinks(profileDir);
  if(await realpath(profileDir)!==path.resolve(profileDir))fail('Canonical private profile required.');
  if(assertOrdinaryProfile!==undefined){
    // Ordinary host supplies the already-admitted private source directory;
    // its original retained root and profile checks replace fixture markers.
    if(typeof assertOrdinaryProfile!=='function'||await assertOrdinaryProfile()!==true)fail('Ordinary private profile owner mismatch.');
  }else{
    const marker=path.join(profileDir,'.rust-profile-owner.json');await noLinks(marker);
    const proof=JSON.parse(await readFile(marker,'utf8'));
    if(proof.schemaVersion!==1||proof.generation!==generation||proof.dataDir!==profileDir)fail('Private profile owner mismatch.');
  }
  const root=path.join(profileDir,'native-file-staging');await mkdir(root,{recursive:true,mode:0o700});await noLinks(root);
  const authorities=new WeakMap(),entries=new Map(),grants=new Map(),pending=new Set(),scope=new AsyncLocalStorage();
  let reserved=0,closed=false,closing;
  function authority(cap) {
    const a=cap&&authorities.get(cap);
    if(!a)fail('Native registrar authority required.','denied');
    if(closed||a.revoked||!a.current())fail('Native file authority is stale.','stale');
    return a;
  }
  function live(entry) {
    authority(entry.cap);
    if(now()>=entry.expires)fail('Native file grant expired.','stale');
  }
  function own(cap,transferId) {
    authority(cap);const entry=entries.get(transferId);
    if(!entry||entry.cap!==cap)fail('Unknown or foreign native file transfer.','denied');
    live(entry);return entry;
  }
  function track(operation) {
    const p=Promise.resolve().then(operation);pending.add(p);
    p.then(()=>pending.delete(p),()=>pending.delete(p));return p;
  }
  async function dispose(entry) {
    if(entry.disposing)return entry.disposing;
    return entry.disposing=(async()=>{
      try{
        grants.delete(entry.grant);
        await entry.file?.close();entry.file=null;
        if(entry.filePath)await unlink(entry.filePath);
        if(entry.dir)await rmdir(entry.dir);
        entries.delete(entry.id);reserved-=entry.totalBytes;
      }catch{fail('Native file cleanup unconfirmed; do not replay.','unknown');}
    })();
  }
  async function locked(entry,operation) {
    if(entry.busy)fail('Native file transfer busy.','busy');
    entry.busy=true;try{return await operation();}finally{entry.busy=false;}
  }
  function claim(cap,grant,purpose) {
    authority(cap);const entry=grants.get(grant);
    if(!entry||entry.cap!==cap||entry.purpose!==purpose)fail('Invalid or consumed native file grant.','denied');
    live(entry);grants.delete(grant);entry.claimed=true;return entry;
  }
  async function verify(entry) {
    live(entry);const stat=await entry.file.stat();
    if(!stat.isFile()||stat.nlink!==1||stat.size!==entry.totalBytes)fail('Native file stage changed.');
    // Existing Work source readers reopen this generated private path. Pin its
    // identity to the retained stage before dispatch, as well as hashing the
    // retained handle; a replacement path is never an alternate import source.
    await noLinks(entry.filePath);const named=await lstat(entry.filePath);
    if(!named.isFile()||named.nlink!==1||named.ino!==stat.ino||named.dev!==0&&stat.dev!==0&&named.dev!==stat.dev||await realpath(entry.filePath)!==entry.filePath)fail('Native file stage pathname identity changed.');
    const hash=createHash('sha256'),buffer=Buffer.alloc(NATIVE_FILE_CHUNK_BYTES);
    try {
      for(let offset=0;offset<entry.totalBytes;){
        live(entry);const {bytesRead}=await entry.file.read(buffer,0,Math.min(buffer.length,entry.totalBytes-offset),offset);
        if(!bytesRead)fail('Incomplete native file stage.');hash.update(buffer.subarray(0,bytesRead));offset+=bytesRead;
      }
      if(hash.digest('hex')!==entry.sha256)fail('Native file stage hash mismatch.');
    }finally{buffer.fill(0);}
    live(entry);
  }
  function register(binding,current,code=false) {
    fields(binding,bindingKeys);
    const revisionValid=code?typeof binding.sourceRevision==='string'&&/^(0|[1-9][0-9]*)$/.test(binding.sourceRevision)&&binding.sourceRevision.length<=20&&BigInt(binding.sourceRevision)<=18446744073709551615n:Number.isSafeInteger(binding.sourceRevision)&&binding.sourceRevision>=0;
    if(closed||binding.generation!==generation||!id(binding.ownerId)||code&&!/^native-code-[1-9][0-9]*$/.test(binding.ownerId)||!code&&/^native-code-/.test(binding.ownerId)||!id(binding.windowId)||!Number.isSafeInteger(binding.documentEpoch)||binding.documentEpoch<0||!revisionValid||binding.itemId!==null&&!id(binding.itemId)||typeof current!=='function')fail('Invalid native registrar binding.');
    const cap=Object.freeze({});authorities.set(cap,{binding:Object.freeze({...binding}),current,revoked:false,code});return cap;
  }
  const api={
    register(binding,current) {
      return register(binding,current);
    },
    registerCode(binding,current) {return register(binding,current,true);},
    revoke(cap) {
      const a=authorities.get(cap);if(!a)fail('Native registrar authority required.');a.revoked=true;
      const admitted=[...pending];
      return track(async()=>{await Promise.allSettled(admitted);for(const e of [...entries.values()])if(e.cap===cap)await dispose(e);return{revoked:true,cleanup:'confirmed'};});
    },
    begin(cap,meta) {return track(async()=>{
      const a=authority(cap);fields(meta,['purpose','name','totalBytes','sha256']);
      const type=TYPES[meta.purpose];if(!type)fail('Invalid native file purpose.');
      if(a.code!==['codeImage','codeConversation'].includes(meta.purpose))fail('Native file purpose does not match registrar.','denied');
      if(!validNativeFileName(meta.name))fail('Invalid native file name.');
      if(!type.extensions.includes(path.extname(meta.name).slice(1).toLowerCase()))fail('Native file type extension rejected.');
      if(!Number.isSafeInteger(meta.totalBytes)||meta.totalBytes<=0||meta.totalBytes>type.bytes||reserved+meta.totalBytes>128*1024*1024||entries.size>=8)fail('Native file staging budget exceeded.');
      if(typeof meta.sha256!=='string'||!/^[a-f0-9]{64}$/.test(meta.sha256))fail('Invalid native file hash.');
      const entry={...meta,id:randomUUID(),cap,expires:now()+60000,offset:0,busy:false};
      entries.set(entry.id,entry);reserved+=meta.totalBytes;
      try {
        const dir=path.join(root,entry.id);await mkdir(dir,{mode:0o700});entry.dir=dir;
        const filePath=path.join(dir,meta.name);entry.file=await open(filePath,'wx+',0o600);entry.filePath=filePath;
        live(entry);return{transferId:entry.id};
      }catch(error){await dispose(entry);throw error;}
    });},
    chunk(cap,p) {return track(async()=>{
      fields(p,['transferId','offset','data']);const e=own(cap,p.transferId);
      return locked(e,async()=>{
        if(e.grant||e.claimed)fail('Native file transfer already sealed.');
        if(!Number.isSafeInteger(p.offset)||p.offset!==e.offset)fail('Native file chunk offset mismatch.');
        if(typeof p.data!=='string'||p.data.length>Math.ceil(NATIVE_FILE_CHUNK_BYTES/3)*4||!/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(p.data))fail('Invalid native file chunk.');
        const bytes=Buffer.from(p.data,'base64');
        try{
          if(!bytes.length||bytes.length>NATIVE_FILE_CHUNK_BYTES||bytes.toString('base64')!==p.data||e.offset+bytes.length>e.totalBytes)fail('Native file chunk budget exceeded.');
          let written=0;while(written<bytes.length){live(e);const {bytesWritten}=await e.file.write(bytes,written,bytes.length-written,e.offset+written);if(!bytesWritten)fail('Incomplete native file write.');written+=bytesWritten;}
          live(e);e.offset+=bytes.length;
          if(e.purpose==='codeConversation')e.expires=now()+60000;
          return{offset:e.offset};
        }finally{bytes.fill(0);}
      });
    });},
    finish(cap,p) {return track(async()=>{
      fields(p,['transferId']);const e=own(cap,p.transferId);
      return locked(e,async()=>{
        if(e.grant||e.claimed)fail('Native file transfer already sealed.');
        if(e.offset!==e.totalBytes)fail('Native file transfer incomplete.');
        try{await e.file.sync();await verify(e);}catch(error){await dispose(e);throw error;}
        e.grant=randomUUID();grants.set(e.grant,e);return{grant:e.grant,bytes:e.totalBytes,sha256:e.sha256};
      });
    });},
    cancel(cap,p) {return track(async()=>{
      fields(p,['transferId']);const e=own(cap,p.transferId);
      if(e.busy||e.claimed)fail('Native file consumer owns pending cleanup.','busy');
      await dispose(e);return{cancelled:true,cleanup:'confirmed'};
    });},
    beginExport(cap,p) {return track(async()=>{
      fields(p,['jobId']);const a=authority(cap);
      if(a.code)fail('Code registrar cannot export Work jobs.','denied');
      if(!id(p.jobId)||typeof acquireOwnedOutput!=='function')fail('Owned Work job export unavailable.','unavailable');
      // Host callback must enforce exact job owner/item/revision and open only
      // its verified managed artifact. There is no path in this request.
      const source=await acquireOwnedOutput(a.binding,p.jobId);let e,sourceClosed=false;
      try{
        authority(cap);
        if(!source?.file||!Number.isSafeInteger(source.totalBytes)||source.totalBytes<1||source.totalBytes>128*1024*1024||reserved+source.totalBytes>128*1024*1024||entries.size>=8)fail('Native export staging budget exceeded.');
        if(!/^[a-f0-9]{64}$/.test(source.sha256??''))fail('Independent Work job output hash required.');
        const stat=await source.file.stat();
        if(!stat.isFile()||stat.nlink!==1||stat.size!==source.totalBytes)fail('Owned Work output changed.');
        e={id:randomUUID(),cap,purpose:'workExport',totalBytes:source.totalBytes,sha256:source.sha256,offset:0,expires:now()+60000};
        entries.set(e.id,e);reserved+=e.totalBytes;
        const dir=path.join(root,e.id);await mkdir(dir,{mode:0o700});e.dir=dir;
        const filePath=path.join(dir,'output.bin');e.file=await open(filePath,'wx+',0o600);e.filePath=filePath;
        const hash=createHash('sha256'),bytes=Buffer.alloc(NATIVE_FILE_CHUNK_BYTES);
        try{
          for(let offset=0;offset<e.totalBytes;){
            live(e);const {bytesRead}=await source.file.read(bytes,0,Math.min(bytes.length,e.totalBytes-offset),offset);
            if(!bytesRead)fail('Incomplete owned Work output.');hash.update(bytes.subarray(0,bytesRead));
            let written=0;while(written<bytesRead){const {bytesWritten}=await e.file.write(bytes,written,bytesRead-written,offset+written);if(!bytesWritten)fail('Incomplete Work export spool.');written+=bytesWritten;}
            offset+=bytesRead;
          }
          if(hash.digest('hex')!==e.sha256)fail('Independent Work output hash mismatch.');
          live(e);await e.file.sync();live(e);await source.file.close();sourceClosed=true;e.sealed=true;
          return{transferId:e.id,totalBytes:e.totalBytes,sha256:e.sha256};
        }finally{bytes.fill(0);}
      }catch(error){if(e)await dispose(e);throw error;}finally{if(!sourceClosed)try{await source?.file?.close();}catch{fail('Owned source output handle cleanup unconfirmed.','unknown');}}
    });},
    exportChunk(cap,p) {return track(async()=>{
      fields(p,['transferId','offset']);const e=own(cap,p.transferId);
      return locked(e,async()=>{
        if(e.purpose!=='workExport'||!e.sealed)fail('Sealed Work export authority required.');
        if(p.offset!==e.offset||e.offset>=e.totalBytes)fail('Native export offset mismatch.');
        const bytes=Buffer.alloc(Math.min(NATIVE_FILE_CHUNK_BYTES,e.totalBytes-e.offset));
        try{
          let offset=0;while(offset<bytes.length){live(e);const {bytesRead}=await e.file.read(bytes,offset,bytes.length-offset,e.offset+offset);if(!bytesRead)fail('Incomplete native export stage.');offset+=bytesRead;}
          live(e);e.offset+=bytes.length;return{offset:e.offset,data:bytes.toString('base64')};
        }finally{bytes.fill(0);}
      });
    });},
    finishExport(cap,p) {return track(async()=>{
      fields(p,['transferId']);const e=own(cap,p.transferId);
      if(e.purpose!=='workExport'||!e.sealed||e.offset!==e.totalBytes||e.busy)fail('Native export transfer incomplete.');
      await dispose(e);return{cleanup:'confirmed'};
    });},
    claimCodeFile(cap,p) {return track(async()=>{
      fields(p,['grant','purpose']);
      if(!authority(cap).code||!['codeImage','codeConversation'].includes(p.purpose))fail('Code file purpose required.','denied');
      const e=claim(cap,p.grant,p.purpose);let released=false;
      try{await verify(e);}catch(error){await dispose(e);throw error;}
      function retained(operation) {return track(()=>locked(e,async()=>{
        if(released||e.disposing||!entries.has(e.id))fail('Code file lease released.','stale');
        await verify(e);return operation();
      }));}
      return Object.freeze({name:e.name,sha256:e.sha256,expiresAt:e.expires,
        verify:()=>retained(()=>undefined),
        readImageBytes:()=>retained(async()=>{
          if(e.purpose!=='codeImage')fail('Code image purpose required.','denied');
          const bytes=Buffer.alloc(e.totalBytes);let returned=false;
          try{
            for(let offset=0;offset<bytes.length;){live(e);const {bytesRead}=await e.file.read(bytes,offset,Math.min(NATIVE_FILE_CHUNK_BYTES,bytes.length-offset),offset);if(!bytesRead)fail('Incomplete Code image.');offset+=bytesRead;}
            if(createHash('sha256').update(bytes).digest('hex')!==e.sha256)fail('Code image changed.');
            live(e);returned=true;return bytes;
          }finally{if(!returned)bytes.fill(0);}
        }),
        conversationSource:()=>retained(()=>{
          if(e.purpose!=='codeConversation')fail('Code conversation purpose required.','denied');
          return e.filePath;
        }),
        beginConversationReview:()=>retained(()=>{
          if(e.purpose!=='codeConversation')fail('Code conversation purpose required.','denied');
          // The original preview lasts ten minutes. Only the claimed, verified
          // conversation stage may retain this longer post-transfer lease.
          e.expires=now()+10*60*1000;
        }),
        release:()=>track(()=>locked(e,async()=>{released=true;if(entries.has(e.id))await dispose(e);return{cleanup:'confirmed'};})),
      });
    });},
    financeImports:{read(c,grant) {return track(async()=>{
      const candidate=grants.get(grant);
      if(!candidate)fail('Invalid or consumed native file grant.','denied');
      const a=authority(candidate.cap);
      if(c?.kind!=='native'||c.generation!==generation||c.ownerId!==a.binding.ownerId)fail('Foreign Finance import owner authority.','denied');
      const e=claim(candidate.cap,grant,'financeCsv');
      try{
        await verify(e);const bytes=Buffer.alloc(e.totalBytes);
        try{
          let offset=0;while(offset<bytes.length){live(e);const {bytesRead}=await e.file.read(bytes,offset,Math.min(NATIVE_FILE_CHUNK_BYTES,bytes.length-offset),offset);if(!bytesRead)fail('Incomplete Finance file.');offset+=bytesRead;}
          live(e);return{text:new TextDecoder('utf-8',{fatal:true}).decode(bytes),name:e.name};
        }finally{bytes.fill(0);}
      }finally{await dispose(e);}
    });}},
    workDialog:{capturedRevision(itemId) {
      const active=scope.getStore();if(!active||!active.active||!active.used||active.entry.purpose!=='workAsset')fail('Private Work asset import revision required.','denied');
      live(active.entry);const binding=authority(active.entry.cap).binding;
      if(binding.itemId!==itemId)fail('Work import revision belongs to another item.','denied');
      return binding.sourceRevision;
    },async showOpenDialog(_window,options) {
      const active=scope.getStore();if(!active||!active.active||active.used)fail('Private Work import authority required.','denied');
      live(active.entry);const ext=path.extname(active.entry.name).slice(1).toLowerCase();
      if(!options?.filters?.some(f=>f.extensions?.includes(ext)))fail('Work picker type does not match grant.');
      active.used=true;return{canceled:false,filePaths:[active.entry.filePath]};
    }},
    runWorkImport(cap,command,dispatch) {return track(async()=>{
      fields(command,['grant','type','itemId','revision']);const a=authority(cap);
      const purpose={importAssets:'workAsset',relinkAsset:'workAsset',importOffice:'workOffice',packageImport:'workPackage'}[command.type];
      if(!purpose||command.itemId!==a.binding.itemId||command.revision!==a.binding.sourceRevision||typeof dispatch!=='function')fail('Work import binding mismatch.','denied');
      const e=claim(cap,command.grant,purpose),active={entry:e,active:true,used:false};let dispatched=false;
      try{
        await verify(e);live(e);dispatched=true;
        const result=await scope.run(active,dispatch);live(e);
        if(!active.used)fail('Work source did not consume its import authority.');return result;
      }catch(error){
        if(dispatched&&(closed||!a.current()||a.revoked))fail('Work import outcome unknown after dispatch; do not replay.','unknown');throw error;
      }finally{active.active=false;await dispose(e);}
    });},
    close() {
      if(closing)return closing;closed=true;
      return closing=(async()=>{
        await Promise.allSettled([...pending]);
        const results=await Promise.allSettled([...entries.values()].map(dispose));
        if(results.some(r=>r.status==='rejected')||entries.size)fail('Native file cleanup unconfirmed.','unknown');
        return{confirmed:true,stagingBytes:reserved};
      })();
    },
  };
  return api;
}
