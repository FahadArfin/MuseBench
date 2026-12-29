import {HostError, MAX_FRAME_BYTES, identifier} from '../shared/native-host-protocol.mjs';
import {prepareSitePreviewBundle} from './site-preview-source.mjs';
import {randomUUID,createHash} from 'node:crypto';

const record=v=>v!==null&&typeof v==='object'&&!Array.isArray(v);
const exact=(v,keys)=>record(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
const id=v=>typeof v==='string'&&/^[A-Za-z0-9][A-Za-z0-9_:./-]{0,199}$/.test(v)&&!v.includes('..');
const digest=v=>typeof v==='string'&&/^[a-f0-9]{64}$/.test(v);
const textMethods={textRead:['path'],textReadChunk:['id','offset'],textWrite:['path','baseHash','sha256','bytes'],textWriteChunk:['id','offset','body'],textCommit:['id']};
const revision=v=>Number.isSafeInteger(v)&&v>=0;
const services=new Set(['sites','spaces','mobile']);
// Native credential entry, providers and arbitrary paths deliberately have no wire operation.
const fields={sites:{create:['title','description','template'],select:['id'],saveFile:['path','text'],saveVersion:['label'],update:['title','description','slug'],clearError:[]},spaces:{create:['name','description','displayName'],select:['id'],refresh:[],openPage:['pageId'],savePage:['pageId','expectedRevision','title','body'],comment:['pageId','text'],resolveComment:['pageId','commentId','resolved'],restorePage:['pageId','revision','expectedRevision'],revokeInvite:['inviteId'],removeMember:['memberId'],clearError:[],clearInvitation:[]},mobile:{status:[],stop:[],revoke:['id']}};
const reject=()=>{throw new HostError('rejected','Invalid retained service operation.');};
export function validateRetainedEnvelope(v,generation){
 if(!exact(v,['protocol','generation','kind','domain','requestId','method','params'])||v.protocol!==2||v.generation!==generation||v.kind!=='retained.native.request'||v.domain!=='retained'||!/^retained-[1-9][0-9]*-[1-9][0-9]*$/.test(v.requestId)||Buffer.byteLength(JSON.stringify(v))>MAX_FRAME_BYTES)reject();
 const p=v.params;
 if(v.method==='close'){if(!exact(p,['requestId'])||!id(p.requestId))reject();return v;}
 if(!record(p)||!services.has(p.service))reject();
 if(v.method==='snapshot'){if(!exact(p,['service']))reject();return v;}
 if(!exact(p,textMethods[v.method]?['service','context',...textMethods[v.method]]:v.method==='command'?['service','context','input']:v.method==='preview'?['service','context']:v.method==='previewManifest'?['service','context','id','index']:v.method==='previewChunk'?['service','context','id','index','offset']:['service','context','path'])||!exact(p.context,['scopeId','generation','revision','selection'])||!id(p.context.scopeId)||p.context.generation!==generation||!revision(p.context.revision)||!(p.context.selection===null||id(p.context.selection)))reject();
 if(textMethods[v.method]){
  if(p.service!=='sites'||Buffer.byteLength(JSON.stringify(v))>=65536)reject();
  if('path'in p&&(typeof p.path!=='string'||p.path.length>512))reject();
  if('id'in p&&!id(p.id))reject();
  if('offset'in p&&(!revision(p.offset)||p.offset>5242880))reject();
  if(v.method==='textWrite'&&(!digest(p.baseHash)||!digest(p.sha256)||!revision(p.bytes)||p.bytes>5242880))reject();
  if(v.method==='textWriteChunk'&&(typeof p.body!=='string'||p.body.length>43692||!/^([A-Za-z0-9+/]{4})*([A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(p.body)))reject();
  return v;
 }
 if(v.method==='preview'){if(p.service!=='sites')reject();return v;}
 if(v.method==='previewManifest'){if(p.service!=='sites'||!id(p.id)||!Number.isSafeInteger(p.index)||p.index<0||p.index>=200)reject();return v;}
 if(v.method==='previewChunk'){if(p.service!=='sites'||!id(p.id)||!Number.isSafeInteger(p.index)||p.index<0||p.index>=200||!Number.isSafeInteger(p.offset)||p.offset<0||p.offset>5242880)reject();return v;}
 if(v.method==='readFile'){if(p.service!=='sites'||typeof p.path!=='string'||p.path.length>512)reject();return v;}
 if(v.method!=='command'||!record(p.input)||!Object.hasOwn(fields[p.service],p.input.type)||Object.keys(p.input).some(k=>k!=='type'&&!fields[p.service][p.input.type].includes(k)))reject();
 return v;
}
export function retainedHostError(error){const code=['rejected','denied','stale','unknown','unavailable'].includes(error?.code)?error.code:'unavailable';return{code,message:code==='unknown'?'Retained service outcome unknown.':'Retained service operation unavailable.'};}
export function createRetainedServicesHostEndpoint({sites,spaces,mobile,generation,getScope,closeOwners=async()=>{},snapshotOwners=[]}){
 identifier(generation,'generation');
 if(typeof getScope!=='function'||!sites?.readState||!spaces?.readState||!mobile?.readStatus)throw new HostError('unavailable','Retained source authorities required.');
 const adapters={sites,spaces,mobile},versions={sites:0,spaces:0,mobile:0},tails={sites:Promise.resolve(),spaces:Promise.resolve(),mobile:Promise.resolve()};
 const active=new Set(),closes=new Map(),unknown=new Set();let closing,closed=false,preview=null,textTransfer=null;
 const unsubs=['sites','spaces'].map(name=>adapters[name].subscribe(()=>versions[name]++));
 const read=name=>name==='mobile'?mobile.readStatus():adapters[name].readState();
 const selected=(name,state)=>name==='mobile'?null:state.activeId??null;
 function context(name,state){const scopeId=getScope();if(!id(scopeId))throw new HostError('unavailable','Source scope unavailable.');return{scopeId,generation,revision:versions[name],selection:selected(name,state)};}
 const same=(a,b)=>a.scopeId===b.scopeId&&a.generation===b.generation&&a.revision===b.revision&&a.selection===b.selection;
 const receipt=()=>({ownerId:'retained',persisted:unknown.size===0,dirty:false,busy:false,confirmed:unknown.size===0,unknown:unknown.size>0});
 async function request(v){
  validateRetainedEnvelope(v,generation);const channel=v.requestId.split('-')[1];
  if(v.method==='close'){
   if(preview?.channel===channel)preview=null;if(textTransfer?.channel===channel)textTransfer=null;
   if(closes.has(channel)){const old=closes.get(channel);if(old.id!==v.params.requestId)throw new HostError('unknown','Close already admitted.');return old.promise;}
   const promise=Promise.allSettled([...active]).then(()=>{if(preview?.channel===channel)preview=null;if(textTransfer?.channel===channel)textTransfer=null;return receipt();});closes.set(channel,{id:v.params.requestId,promise});return promise;
  }
  if(closed||closing||closes.has(channel))return{status:'unavailable'};
  const p=v.params,name=p.service;
  if(unknown.has(name)&&(v.method==='command'||v.method==='textCommit'||v.method==='textWrite'))return{status:'unknown'};
  const job=tails[name].then(async()=>{
   try{
    const before=await read(name),scope=context(name,before);
    if(v.method==='snapshot')return{status:'completed',service:name,context:scope,state:before,capabilities:adapters[name].capabilities()};
    if(!same(scope,p.context))return{status:'stale'};
    if(v.method==='preview'){
     preview=null;if(!before.site||!before.previewUrl)return{status:'unavailable'};
     const bundle=await sites.getBundle(before.site.id,before.site.draftHash);if(!bundle)return{status:'unavailable'};
     const prepared=await prepareSitePreviewBundle({bundle,siteId:before.site.id,draftHash:before.site.draftHash,previewUrl:before.previewUrl});if(!prepared)return{status:'unavailable'};
     const {manifest,buffers}=prepared,resources=manifest.resources;
     if(!same(scope,context(name,await read(name))))return{status:'stale'};
     preview={manifest,buffers,channel,context:scope,index:0,offset:0,manifestOffset:Math.min(4,resources.length)};
     return{status:'completed',service:name,context:scope,preview:{...manifest,resources:resources.slice(0,4),offset:0,totalResources:resources.length}};
    }
    if(v.method==='previewManifest'){
     if(!preview||preview.channel!==channel||preview.manifest.id!==p.id||preview.manifest.expiresAt<Date.now()||!same(preview.context,scope)||preview.manifestOffset!==p.index)return{status:'stale'};
     const offset=p.index,resources=preview.manifest.resources.slice(offset,offset+4);preview.manifestOffset+=resources.length;
     return{status:'completed',service:name,context:scope,preview:{...preview.manifest,resources,offset,totalResources:preview.manifest.resources.length}};
    }
    if(v.method==='previewChunk'){
     if(!preview||preview.channel!==channel||preview.manifest.id!==p.id||preview.manifest.expiresAt<Date.now()||!same(preview.context,scope)||preview.manifestOffset!==preview.manifest.resources.length||preview.index!==p.index||preview.offset!==p.offset){if(preview?.manifest.expiresAt<Date.now())preview=null;return{status:'stale'};}
     const current=preview,b=preview.buffers[p.index],end=Math.min(b.length,p.offset+32768),done=end===b.length;
     const chunk={id:p.id,index:p.index,offset:p.offset,body:b.subarray(p.offset,end).toString('base64'),done};
     if(done){preview.buffers[p.index]=null;preview.index++;preview.offset=0;}else preview.offset=end;
     if(preview.index===preview.buffers.length)preview=null;
     return{status:'completed',service:name,context:scope,chunk};
    }
    if(v.method==='textRead'||v.method==='textWrite'){
     textTransfer=null;
     // Source readFile validates the selected site's declared bundle path.
     const current=(await sites.readFile(p.path))?.text;if(typeof current!=='string')return{status:'unavailable'};
     const bytes=Buffer.from(current,'utf8');if(bytes.length>5242880)return{status:'unavailable'};
     const baseHash=createHash('sha256').update(bytes).digest('hex');
     if(v.method==='textWrite'&&p.baseHash!==baseHash)return{status:'stale'};
     if(!same(scope,context(name,await read(name))))return{status:'stale'};
     const meta={id:randomUUID(),path:p.path,baseHash,sha256:v.method==='textRead'?baseHash:p.sha256,bytes:v.method==='textRead'?bytes.length:p.bytes,offset:0,expiresAt:Date.now()+120000};
     textTransfer={meta,channel,context:scope,write:v.method==='textWrite',buffer:v.method==='textRead'?bytes:Buffer.alloc(p.bytes)};
     return{status:'completed',service:name,context:scope,text:meta};
    }
    if(['textReadChunk','textWriteChunk','textCommit'].includes(v.method)){
     const transfer=textTransfer;
     if(!transfer||transfer.channel!==channel||transfer.meta.id!==p.id||transfer.meta.expiresAt<Date.now()||!same(transfer.context,scope)){if(transfer?.meta.expiresAt<Date.now())textTransfer=null;return{status:'stale'};}
     const meta=transfer.meta;
     if(v.method==='textReadChunk'){
      if(transfer.write||p.offset!==meta.offset)return{status:'stale'};
      const end=Math.min(meta.bytes,p.offset+32768),body=transfer.buffer.subarray(p.offset,end).toString('base64');meta.offset=end;
      const result={status:'completed',service:name,context:scope,text:{...meta},body};if(end===meta.bytes)textTransfer=null;return result;
     }
     if(!transfer.write)return{status:'stale'};
     if(v.method==='textWriteChunk'){
      const part=Buffer.from(p.body,'base64');if(p.offset!==meta.offset||part.length===0||part.length>32768||meta.offset+part.length>meta.bytes)return{status:'stale'};
      part.copy(transfer.buffer,meta.offset);meta.offset+=part.length;return{status:'completed',service:name,context:scope,text:{...meta}};
     }
     if(unknown.has(name))return{status:'unknown'};
     if(meta.offset!==meta.bytes||createHash('sha256').update(transfer.buffer).digest('hex')!==meta.sha256){textTransfer=null;return{status:'denied'};}
     const content=new TextDecoder('utf-8',{fatal:true}).decode(transfer.buffer);
     const current=(await sites.readFile(meta.path))?.text;
     if(typeof current!=='string'||createHash('sha256').update(current,'utf8').digest('hex')!==meta.baseHash||!same(scope,context(name,await read(name)))){textTransfer=null;return{status:'stale'};}
     // Revoke before the sole mutation. No repeated commit can replay it.
     textTransfer=null;preview=null;
     const state=await sites.saveText(meta.path,content);versions.sites++;
     if(state.error)unknown.add(name);
     const currentContext=context(name,state);if(currentContext.scopeId!==scope.scopeId)unknown.add(name);
     return{status:unknown.has(name)?'unknown':'completed',service:name,context:currentContext,state,capabilities:sites.capabilities()};
    }
    if(v.method==='readFile')return{status:'completed',service:name,context:scope,file:await sites.readFile(p.path)};
    if(unknown.has(name))return{status:'unknown'};
    if(name==='sites'){preview=null;textTransfer=null;}const state=await adapters[name].command(p.input);versions[name]++;
    // A source may return an error after an admitted mutation; absence of a
    // conflict is not proof of no effect. Fence rather than replay it.
    const readOnly=['refresh','openPage','status','clearError','clearInvitation','select'].includes(p.input.type);
    if(state.error&&!state.conflict&&!readOnly)unknown.add(name);
    const current=context(name,state);
    if(current.scopeId!==scope.scopeId){unknown.add(name);return{status:'unknown'};}
    return{status:unknown.has(name)?'unknown':'completed',service:name,context:current,state,capabilities:adapters[name].capabilities()};
   }catch{if(v.method==='command'||v.method==='textCommit'){unknown.add(name);return{status:'unknown'};}return{status:'unavailable'};}
  });
  tails[name]=job.catch(()=>{});active.add(job);try{return await job;}finally{active.delete(job);}
 }
 return{request,snapshotOwners,createPreviewHandler:()=>sites.createPreviewHandler(),
  shutdownState:()=>({blocked:unknown.size>0,unknown:unknown.size>0}),
  close(){return closing??=(async()=>{await Promise.allSettled([...active]);preview=null;textTransfer=null;for(const off of unsubs)off();const result=await Promise.allSettled(Object.values(adapters).map(a=>a.close()));if(result.some(r=>r.status==='rejected'))unknown.add('cleanup');try{await closeOwners();}catch{unknown.add('cleanup');}closed=true;return receipt();})();},
 };
}
