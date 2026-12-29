// Private authenticated identities, not a source observer or native owner.
import {createHash,createHmac,timingSafeEqual} from 'node:crypto';
import {validateHistoryRevisionRequest} from '../shared/native-history-revision-protocol.mjs';

const fail=code=>{throw Object.assign(Error('History token is unavailable.'),{code});};
const requireToken=value=>{if(!value)fail('stale');};
const id=value=>typeof value==='string'&&value.length>0&&value.length<=200&&value.isWellFormed()&&!/[\u0000-\u001f]/.test(value);
const uint=value=>Number.isSafeInteger(value)&&value>=0;
const hash=value=>typeof value==='string'&&/^[a-f0-9]{64}$/.test(value);
const sha=value=>createHash('sha256').update(value,'utf8').digest('hex');
const sameStamp=(a,b)=>a?.status==='current'&&b?.status==='current'&&['storeGeneration','taskId','taskRevision','databaseEpoch'].every(key=>a[key]===b[key]);
const freeze=value=>{if(value&&typeof value==='object'){for(const item of Object.values(value))freeze(item);Object.freeze(value);}return value;};
function captureBinding(value){
 // Do not evaluate even the context header's getters before H3a can reject it.
 const descriptors=value&&Object.getOwnPropertyDescriptors(value),lease=descriptors?.lease;
 if(!descriptors||!Object.hasOwn(descriptors.generation??{},'value')||!Object.hasOwn(lease??{},'value'))fail('invalid');
 const leaseDescriptors=lease.value&&Object.getOwnPropertyDescriptors(lease.value);
 if(!leaseDescriptors||!Object.hasOwn(leaseDescriptors.leaseId??{},'value'))fail('invalid');
 validateHistoryRevisionRequest({protocol:2,generation:descriptors.generation.value,contract:'native-code-history-v1',endpointVersion:1,kind:'history.native.request',domain:'code-history',requestId:'codec-context',method:'observe',leaseId:leaseDescriptors.leaseId.value,params:{}},value);
 return freeze(structuredClone(value));
}

export function createHistoryRevisionTokenCodec({key,binding}){
 if(!Buffer.isBuffer(key)||key.length!==32)fail('invalid');
 // Reuse the exact H3a identity/context bounds, without creating source authority.
 const bound=captureBinding(binding),{generation,lease}=bound;let closed=false;
 function alive(){if(closed)fail('closing');}
 function stamp(value){
  requireToken(value&&Object.keys(value).length===5&&value.status==='current'&&value.storeGeneration===lease.storeGeneration&&lease.targets.some(t=>t.taskId===value.taskId)&&uint(value.taskRevision)&&uint(value.databaseEpoch));
  return{status:'current',storeGeneration:value.storeGeneration,taskId:value.taskId,taskRevision:value.taskRevision,databaseEpoch:value.databaseEpoch};
 }
 function common(type,revision){
  const current=stamp(revision),target=lease.targets.find(t=>t.taskId===current.taskId);
  return[1,'native-code-history-v1',type,generation,lease.leaseId,lease.sourceOwnerEpoch,lease.storeGeneration,target.projectId,target.taskId,current.taskRevision,current.databaseEpoch];
 }
 function identity(slots,messageId,total){return sha(JSON.stringify([1,'native-code-history-body-identity-v1',...slots.slice(3,11),messageId,total]));}
 function seal(payload){
  alive();const encoded=Buffer.from(JSON.stringify(payload),'utf8').toString('base64url'),signed='h3h1.'+encoded;
  const token=signed+'.'+createHmac('sha256',key).update(signed,'ascii').digest('base64url');if(token.length>4096)fail('capacity');return token;
 }
 function open(token,type){
  alive();requireToken(typeof token==='string'&&token.length<=4096);
  const match=/^h3h1\.([A-Za-z0-9_-]+)\.([A-Za-z0-9_-]{43})$/.exec(token);requireToken(match);
  const payload=Buffer.from(match[1],'base64url'),signature=Buffer.from(match[2],'base64url');
  requireToken(payload.length<=4096&&payload.toString('base64url')===match[1]&&signature.length===32&&signature.toString('base64url')===match[2]);
  requireToken(timingSafeEqual(signature,createHmac('sha256',key).update('h3h1.'+match[1],'ascii').digest()));
  let slots;try{slots=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(payload));}catch{fail('stale');}
  requireToken(Array.isArray(slots)&&slots.length===({page:12,body:14,chunk:16})[type]&&slots[0]===1&&slots[1]==='native-code-history-v1'&&slots[2]===type);
  requireToken(slots[3]===generation&&slots[4]===lease.leaseId&&slots[5]===lease.sourceOwnerEpoch&&slots[6]===lease.storeGeneration);
  requireToken(lease.targets.some(t=>t.projectId===slots[7]&&t.taskId===slots[8])&&uint(slots[9])&&uint(slots[10])&&id(slots[11]));
  if(type!=='page')requireToken(uint(slots[12])&&slots[12]<=1048576&&hash(slots[13])&&slots[13]===identity(slots,slots[11],slots[12]));
  if(type==='chunk')requireToken(hash(slots[14])&&uint(slots[15])&&slots[15]>0&&slots[15]<slots[12]);
  requireToken(Buffer.from(JSON.stringify(slots),'utf8').equals(payload));
  return slots;
 }
 function decoded(slots){return{target:{projectId:slots[7],taskId:slots[8]},historyRevision:{status:'current',storeGeneration:slots[6],taskId:slots[8],taskRevision:slots[9],databaseEpoch:slots[10]}};}
 function openBody(bodyRef){const slots=open(bodyRef,'body');return{...decoded(slots),messageId:slots[11],totalUtf16Length:slots[12],bodyBindingSha256:slots[13]};}
 return Object.freeze({
  sealPage({historyRevision,beforeMessageId}){alive();requireToken(id(beforeMessageId));return seal([...common('page',historyRevision),beforeMessageId]);},
  sealBody({historyRevision,messageId,totalUtf16Length}){alive();requireToken(id(messageId)&&uint(totalUtf16Length)&&totalUtf16Length<=1048576);const slots=common('body',historyRevision),bodyBindingSha256=identity(slots,messageId,totalUtf16Length);return{bodyRef:seal([...slots,messageId,totalUtf16Length,bodyBindingSha256]),bodyBindingSha256};},
  sealChunk({bodyRef,offset}){const body=openBody(bodyRef);requireToken(uint(offset)&&offset>0&&offset<body.totalUtf16Length);return seal([...common('chunk',body.historyRevision),body.messageId,body.totalUtf16Length,body.bodyBindingSha256,sha(bodyRef),offset]);},
  openPage(token,expectedCurrent){const slots=open(token,'page'),value=decoded(slots);requireToken(sameStamp(value.historyRevision,stamp(expectedCurrent)));return{...value,beforeMessageId:slots[11]};},
  openBody,
  openChunk(cursor,bodyRef){const body=openBody(bodyRef),slots=open(cursor,'chunk');requireToken(sameStamp(body.historyRevision,decoded(slots).historyRevision)&&slots[7]===body.target.projectId&&slots[11]===body.messageId&&slots[12]===body.totalUtf16Length&&slots[13]===body.bodyBindingSha256&&slots[14]===sha(bodyRef));return{offset:slots[15]};},
  close(){if(!closed){closed=true;key.fill(0);}},
 });
}
