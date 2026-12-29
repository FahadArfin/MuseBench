// Independent H3a data validation only. No owner, reader, endpoint or registration.
import {createHash} from 'node:crypto';
export const HISTORY_REVISION_CONTRACT=Object.freeze({id:'native-code-history-v1',protocol:2,endpointVersion:1,domain:'code-history',registered:false,sourceAuthority:false,nativePreservation:false,bodyBinding:'identity-not-content'});
export const HISTORY_REVISION_METHODS=Object.freeze(['bind','observe','readPage','readBody','idleStart','idleObserve','idleEnd','ack','close']);
export const HISTORY_REVISION_LIMITS=Object.freeze({bindAttempts:1,leases:1,lifetimeRequestIds:100000,sentAckSlots:64,pendingDescriptors:1,lastAckDuplicates:1,observedTasks:8,inFlight:32,queueBytes:8388608,frameBytes:1048576,pageBytes:524288,pageRecords:100,sourcePageRecords:50,sourceTextUnits:12000,chunkBytes:65536,tokenUnits:4096,canonicalTextUnits:1048576});
const UNKNOWN=['external-database-change','write-outcome-unknown','revision-exhausted'],MAX_U64=18446744073709551615n;
const own=(value,key)=>Object.hasOwn(value,key);
function invalid(){throw Object.assign(Error('Invalid history revision protocol data.'),{code:'invalid'});}
function need(value){if(!value)invalid();}
// Reject getters before evaluating any request/context field. This accepts data,
// not executable local request objects, and never normalizes identity strings.
function data(value){
 let nodes=0;const ancestors=new Set();
 function visit(item,depth){
  need(++nodes<=10000&&depth<=32);
  if(item===null||typeof item==='boolean')return;
  if(typeof item==='number'){need(Number.isFinite(item));return;}
  if(typeof item==='string'){need(item.length<=HISTORY_REVISION_LIMITS.frameBytes&&item.isWellFormed());return;}
  need(typeof item==='object'&&!ancestors.has(item));
  const array=Array.isArray(item),prototype=Object.getPrototypeOf(item);
  need(array?prototype===Array.prototype:prototype===Object.prototype||prototype===null);
  const descriptors=Object.getOwnPropertyDescriptors(item),keys=Reflect.ownKeys(descriptors);
  if(array){need(item.length<=100&&keys.length===item.length+1);for(let i=0;i<item.length;i++)need(own(descriptors,String(i)));}
  else need(keys.length<=32);
  ancestors.add(item);
  for(const key of keys){if(array&&key==='length')continue;need(typeof key==='string');const descriptor=descriptors[key];need(own(descriptor,'value')&&descriptor.enumerable);if(array)need(/^(0|[1-9][0-9]*)$/.test(key)&&Number(key)<item.length);visit(descriptor.value,depth+1);}
  ancestors.delete(item);
 }
 visit(value,0);
}
function record(value,required,optional=[]){need(value!==null&&typeof value==='object'&&!Array.isArray(value));need(required.every(key=>own(value,key))&&Object.keys(value).every(key=>required.includes(key)||optional.includes(key)));}
function text(value,max,min=0,maxBytes){need(typeof value==='string'&&value.length>=min&&value.length<=max);if(maxBytes!==undefined)need(Buffer.byteLength(value,'utf8')<=maxBytes);}
function id(value){text(value,200,1);need(!/[\u0000-\u001f]/.test(value));}
function uuid(value){need(typeof value==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value));}
function hash(value){need(typeof value==='string'&&/^[0-9a-f]{64}$/.test(value));}
function integer(value,max=Number.MAX_SAFE_INTEGER,min=0){need(Number.isSafeInteger(value)&&value>=min&&value<=max);}
function serial(value,positive=false){need(typeof value==='string'&&/^(0|[1-9][0-9]{0,19})$/.test(value));const parsed=BigInt(value);need(parsed<=MAX_U64&&(!positive||parsed>0n));}
function bool(value){need(typeof value==='boolean');}
function token(value){text(value,4096,1);}
function cursor(value){if(value!==null)token(value);}
function same(a,b){if(a===b)return true;if(!a||!b||typeof a!=='object'||typeof b!=='object'||Array.isArray(a)!==Array.isArray(b))return false;const keys=Object.keys(a);return keys.length===Object.keys(b).length&&keys.every(key=>own(b,key)&&same(a[key],b[key]));}
function target(value){record(value,['projectId','taskId']);id(value.projectId);id(value.taskId);}
function targets(value){need(Array.isArray(value)&&value.length>=1&&value.length<=8);const tasks=new Set();for(const item of value){target(item);need(!tasks.has(item.taskId));tasks.add(item.taskId);}}
function lease(value){record(value,['leaseId','sourceOwnerEpoch','storeGeneration','targets']);uuid(value.leaseId);uuid(value.sourceOwnerEpoch);uuid(value.storeGeneration);targets(value.targets);}
function cause(value){
 need(value&&typeof value==='object');
 switch(value.kind){
  case 'code-event':record(value,['kind','codeRevision','resync']);serial(value.codeRevision);bool(value.resync);break;
  case 'code-receipt':record(value,['kind','requestId','method','outcome','codeRevision']);id(value.requestId);id(value.method);need(['applied','rejected','unknown'].includes(value.outcome));serial(value.codeRevision);break;
  case 'code-snapshot':record(value,['kind','requestId','codeRevision']);id(value.requestId);serial(value.codeRevision);break;
  case 'history-retry':record(value,['kind','version','previousSourceSerial','codeRevision']);need(value.version===1);serial(value.previousSourceSerial,true);serial(value.codeRevision);break;
  case 'history-observation':record(value,['kind']);break;
  default:invalid();
 }
}
function context(value,event=false){record(value,event?['generation','lease','expectedCause']:['generation','lease']);id(value.generation);if(value.lease!==null)lease(value.lease);if(event){need(value.lease!==null);cause(value.expectedCause);}}
function stamp(value,store,task,onlyCurrent=false){
 need(value&&typeof value==='object');
 const status=value.status;need(['current','pending','unknown'].includes(status)&&(!onlyCurrent||status==='current'));
 record(value,status==='current'?['status','storeGeneration','taskId','taskRevision','databaseEpoch']:['status','storeGeneration','taskId','databaseEpoch','reason']);
 uuid(value.storeGeneration);need(value.storeGeneration===store);id(value.taskId);if(task!==undefined)need(value.taskId===task);integer(value.databaseEpoch);
 if(status==='current')integer(value.taskRevision);else need(status==='pending'?value.reason==='history-transaction-unsettled':UNKNOWN.includes(value.reason));
}
function observations(value,binding){need(Array.isArray(value)&&value.length===binding.targets.length);for(let i=0;i<value.length;i++){const item=value[i];record(item,['target','historyRevision']);target(item.target);need(same(item.target,binding.targets[i]));stamp(item.historyRevision,binding.storeGeneration,item.target.taskId);}}
function common(value,kind,generation){need(value.protocol===2&&value.contract==='native-code-history-v1'&&value.endpointVersion===1&&value.domain==='code-history'&&value.kind===kind);id(value.generation);need(value.generation===generation);}
function frame(value,page=false){need(Buffer.byteLength(JSON.stringify(value),'utf8')<=HISTORY_REVISION_LIMITS.frameBytes);if(page)need(Buffer.byteLength(JSON.stringify(value),'utf8')+4<=HISTORY_REVISION_LIMITS.pageBytes);}
function requireBound(binding,task){need(binding!==null);if(task!==undefined)need(binding.targets.some(item=>item.taskId===task));}
function request(value,ctx){
 data(value);data(ctx);context(ctx);need(value&&typeof value==='object'&&HISTORY_REVISION_METHODS.includes(value.method));
 const bind=value.method==='bind';record(value,['protocol','generation','contract','endpointVersion','kind','domain','requestId','method','params',...(bind?[]:['leaseId'])]);common(value,'history.native.request',ctx.generation);id(value.requestId);
 if(bind)need(ctx.lease===null);else{requireBound(ctx.lease);uuid(value.leaseId);need(value.leaseId===ctx.lease.leaseId);}
 const p=value.params;
 switch(value.method){
  case 'bind':record(p,['targets']);targets(p.targets);break;
  case 'observe':record(p,[],['codeWatermark']);if(own(p,'codeWatermark'))need(p.codeWatermark===true);break;
  case 'close':record(p,[]);break;
  case 'idleStart':record(p,['target','expectedHistoryRevision','expectedCodeRevision','loadedIdsSha256','loadedContentSha256']);target(p.target);need(p.target.projectId==='fixture-project-history'&&p.target.taskId==='fixture-history');requireBound(ctx.lease,p.target.taskId);need(ctx.lease.targets.some(t=>same(t,p.target)));stamp(p.expectedHistoryRevision,ctx.lease.storeGeneration,p.target.taskId,true);serial(p.expectedCodeRevision);hash(p.loadedIdsSha256);hash(p.loadedContentSha256);break;
  case 'idleObserve':case 'idleEnd':record(p,['sessionId']);uuid(p.sessionId);break;
  case 'readPage':record(p,['taskId','expectedHistoryRevision','pageSize'],['cursor']);id(p.taskId);requireBound(ctx.lease,p.taskId);stamp(p.expectedHistoryRevision,ctx.lease.storeGeneration,p.taskId,true);integer(p.pageSize,100,1);if(own(p,'cursor'))token(p.cursor);break;
  case 'readBody':record(p,['bodyRef'],['cursor']);token(p.bodyRef);if(own(p,'cursor'))token(p.cursor);break;
  case 'ack':record(p,['sourceSerial']);serial(p.sourceSerial,true);break;
 }
 frame(value);return value;
}
function coverage(value){need(['app-received','retained-legacy'].includes(value));}
function preview(value){
 record(value,['id','role','at','textPreview','previewIncomplete','captureTruncated','bodyRef','bodyBindingSha256','totalUtf16Length','attachments'],['turnId']);id(value.id);need(['user','assistant','system'].includes(value.role));text(value.at,100,0,100);if(own(value,'turnId'))id(value.turnId);
 text(value.textPreview,8192,0,8192);bool(value.previewIncomplete);bool(value.captureTruncated);token(value.bodyRef);hash(value.bodyBindingSha256);integer(value.totalUtf16Length,1048576);need(value.textPreview.length<=value.totalUtf16Length&&value.previewIncomplete===(value.textPreview.length<value.totalUtf16Length));
 need(Array.isArray(value.attachments)&&value.attachments.length<=20);for(const item of value.attachments){record(item,['id','name','mime']);id(item.id);text(item.name,200,0,200);text(item.mime,100,0,100);}
}
function page(value){
 record(value,['messages','nextCursor','coverage','total']);need(Array.isArray(value.messages)&&value.messages.length<=100);const ids=new Set();for(const item of value.messages){preview(item);need(!ids.has(item.id));ids.add(item.id);}cursor(value.nextCursor);need(value.nextCursor===null||value.messages.length>0);coverage(value.coverage);integer(value.total);need(value.total>=value.messages.length);
}
function chunk(value){
 record(value,['text','offset','totalUtf16Length','bodyBindingSha256','chunkSha256','nextCursor','captureTruncated','coverage']);text(value.text,12000,0,65536);integer(value.offset,1048576);integer(value.totalUtf16Length,1048576);const end=value.offset+value.text.length;need(end<=value.totalUtf16Length);hash(value.bodyBindingSha256);hash(value.chunkSha256);need(createHash('sha256').update(value.text,'utf8').digest('hex')===value.chunkSha256);cursor(value.nextCursor);bool(value.captureTruncated);coverage(value.coverage);
 if(value.totalUtf16Length===0)need(value.offset===0&&value.text===''&&value.nextCursor===null);
 else{need(value.text.length>0);need(end===value.totalUtf16Length?value.nextCursor===null:value.nextCursor!==null);}
}
function idleReceipt(value,req,ctx){
 const keys=['sessionId','state','sourceOwner','leaseId','sourceOwnerEpoch','target','historyRevision','codeRevision','planSha256','phaseId','selection','retainedCount','ordinalScope','firstOrdinal','lastOrdinal','corpusSha256','retainedContentSha256','loadedCount','loadedFirstId','loadedLastId','loadedIdsSha256','loadedContentSha256','activeRuntimeCount','controllerStreamTasks','startedAtMs','observedAtMs','elapsedMs','durationMs'];
 record(value,keys);uuid(value.sessionId);need(value.state===({idleStart:'started',idleObserve:'observed',idleEnd:'ended'}[req.method]));
 record(value.sourceOwner,['id','generation','pid']);id(value.sourceOwner.id);id(value.sourceOwner.generation);need(value.sourceOwner.generation===ctx.generation);integer(value.sourceOwner.pid,4294967295,1);
 need(value.leaseId===ctx.lease.leaseId&&value.sourceOwnerEpoch===ctx.lease.sourceOwnerEpoch);
 target(value.target);need(value.target.projectId==='fixture-project-history'&&value.target.taskId==='fixture-history'&&ctx.lease.targets.some(t=>same(t,value.target)));
 stamp(value.historyRevision,ctx.lease.storeGeneration,value.target.taskId,true);serial(value.codeRevision);hash(value.planSha256);id(value.phaseId);token(value.selection);
 need(value.retainedCount===10000&&value.ordinalScope==='sealed-corpus-zero-based'&&value.firstOrdinal===0&&value.lastOrdinal===9999&&value.loadedCount===600&&value.loadedFirstId==='message-09400'&&value.loadedLastId==='message-09999'&&value.activeRuntimeCount===0&&value.controllerStreamTasks===0&&value.durationMs===120000);
 for(const key of ['corpusSha256','retainedContentSha256','loadedIdsSha256','loadedContentSha256'])hash(value[key]);
 for(const key of ['startedAtMs','observedAtMs','elapsedMs'])integer(value[key]);
 need(value.observedAtMs>=value.startedAtMs&&value.elapsedMs===value.observedAtMs-value.startedAtMs&&value.elapsedMs<=130000);
 if(req.method==='idleStart')need(value.elapsedMs===0&&same(value.target,req.params.target)&&same(value.historyRevision,req.params.expectedHistoryRevision)&&value.codeRevision===req.params.expectedCodeRevision&&value.loadedIdsSha256===req.params.loadedIdsSha256&&value.loadedContentSha256===req.params.loadedContentSha256);
 else need(value.sessionId===req.params.sessionId);
 if(req.method==='idleEnd')need(value.elapsedMs>=120000);
}
function failure(value){
 need(value&&typeof value==='object');need(['invalid','unavailable','pending','stale','unknown','capacity','closing'].includes(value.code));record(value,['code','message'],['reason']);text(value.message,500,1);
 if(value.code==='pending')need(value.reason==='history-transaction-unsettled');else if(value.code==='unknown')need(UNKNOWN.includes(value.reason));else need(!own(value,'reason'));
}
function response(value,req,ctx){
 request(req,ctx);data(value);record(value,['protocol','generation','contract','endpointVersion','kind','domain','requestId','method',...(req.method==='bind'?[]:['leaseId'])],['result','error']);common(value,'history.native.response',ctx.generation);need(value.requestId===req.requestId&&value.method===req.method);if(req.method!=='bind')need(value.leaseId===req.leaseId);need(own(value,'result')!==own(value,'error'));
 if(own(value,'error')){failure(value.error);frame(value);return value;}
 const r=value.result;
 switch(req.method){
  case 'bind':record(r,['lease','sourceSerial','observations']);lease(r.lease);need(same(r.lease.targets,req.params.targets));serial(r.sourceSerial,true);observations(r.observations,r.lease);break;
  case 'observe':record(r,['sourceSerial','observations',...(req.params.codeWatermark===true?['codeRevision']:[])]);serial(r.sourceSerial,true);if(req.params.codeWatermark===true)serial(r.codeRevision);observations(r.observations,ctx.lease);break;
  case 'readPage':record(r,['sourceSerial','codeRevision','historyRevision','page']);serial(r.sourceSerial,true);serial(r.codeRevision);stamp(r.historyRevision,ctx.lease.storeGeneration,req.params.taskId,true);need(same(r.historyRevision,req.params.expectedHistoryRevision));page(r.page);need(r.page.messages.length<=req.params.pageSize);break;
  case 'readBody':record(r,['sourceSerial','codeRevision','historyRevision','chunk']);serial(r.sourceSerial,true);serial(r.codeRevision);stamp(r.historyRevision,ctx.lease.storeGeneration,undefined,true);requireBound(ctx.lease,r.historyRevision.taskId);chunk(r.chunk);break;
  case 'idleStart':case 'idleObserve':case 'idleEnd':record(r,['sourceSerial','codeRevision','idle']);serial(r.sourceSerial,true);serial(r.codeRevision);idleReceipt(r.idle,req,ctx);need(r.codeRevision===r.idle.codeRevision);break;
  case 'ack':record(r,['acknowledgedSourceSerial']);serial(r.acknowledgedSourceSerial,true);need(r.acknowledgedSourceSerial===req.params.sourceSerial);break;
  case 'close':record(r,['admissionClosed','pendingReads']);need(r.admissionClosed===true&&r.pendingReads===0);break;
 }
 frame(value,req.method==='readPage');return value;
}
function event(value,ctx){
 data(value);data(ctx);context(ctx,true);record(value,['protocol','generation','contract','endpointVersion','kind','domain','leaseId','sourceSerial','cause','observations']);common(value,'history.native.invalidated',ctx.generation);need(value.leaseId===ctx.lease.leaseId);serial(value.sourceSerial,true);cause(value.cause);if(value.cause.kind==='history-retry')need(BigInt(value.cause.previousSourceSerial)<BigInt(value.sourceSerial));need(same(value.cause,ctx.expectedCause));observations(value.observations,ctx.lease);frame(value);return value;
}
function validate(work){try{return work();}catch{invalid();}}
export function validateHistoryRevisionRequest(value,ctx){return validate(()=>request(value,ctx));}
export function validateHistoryRevisionResponse(value,req,ctx){return validate(()=>response(value,req,ctx));}
export function validateHistoryRevisionEvent(value,ctx){return validate(()=>event(value,ctx));}
