// Private synchronous projection of the actual controller's H2 scoped reads.
// This module creates no controller, database, endpoint or publisher authority.
import {randomBytes,createHash} from 'node:crypto';
import {validateHistoryRevisionRequest,validateHistoryRevisionResponse} from '../shared/native-history-revision-protocol.mjs';
import {createHistoryRevisionTokenCodec} from './history-revision-tokens.mjs';

const fail=code=>{throw Object.assign(Error('Qualified history read is unavailable.'),{code});};
const need=value=>{if(!value)fail('stale');};
const freeze=value=>{if(value&&typeof value==='object'){for(const item of Object.values(value))freeze(item);Object.freeze(value);}return value;};
const id=value=>typeof value==='string'&&value.length>0&&value.length<=200&&value.isWellFormed()&&!/[\u0000-\u001f]/.test(value);
const uint=value=>Number.isSafeInteger(value)&&value>=0;
const serial=(value,positive=false)=>typeof value==='string'&&/^(0|[1-9][0-9]{0,19})$/.test(value)&&BigInt(value)<=18446744073709551615n&&(!positive||BigInt(value)>0n);
// Emit only actual code points; never replace a split source surrogate.
function prefix(text,bytes){let used=0,end=0;for(const point of text){const size=Buffer.byteLength(point,'utf8');if(used+size>bytes)break;used+=size;end+=point.length;}return text.slice(0,end);}
function sourceText(message,offset){
 need(message&&id(message.id)&&['user','assistant','system'].includes(message.role)&&typeof message.text==='string'&&uint(message.textLength)&&message.textLength<=1048576&&message.offset===offset&&offset+message.text.length<=message.textLength&&message.text.length<=12000&&typeof message.captureTruncated==='boolean');
 const text=message.text;need(!text.length||text.charCodeAt(0)<0xdc00||text.charCodeAt(0)>0xdfff);
 const trailing=text.length&&text.charCodeAt(text.length-1)>=0xd800&&text.charCodeAt(text.length-1)<=0xdbff;
 if(trailing){need(offset+text.length<message.textLength);need(text.slice(0,-1).isWellFormed());return text.slice(0,-1);}
 need(text.isWellFormed());return text;
}
function sourcePage(page,limit){
 need(page&&Array.isArray(page.messages)&&page.messages.length<=limit&&uint(page.total)&&page.total>=page.messages.length&&['app-received','retained-legacy'].includes(page.coverage)&&(page.before===null||id(page.before)));
 need(page.before===null||page.messages.length>0&&page.before===page.messages[0].id);return page;
}

export function createQualifiedHistoryReader(binding,{assertAdmission,validateBinding,withReadScope}){
 // Parse plain data before cloning or touching the actual source.
 const descriptors=binding&&Object.getOwnPropertyDescriptors(binding),lease=descriptors?.lease;
 if(!descriptors||!Object.hasOwn(descriptors.generation??{},'value')||!Object.hasOwn(lease??{},'value'))fail('invalid');
 const leaseDescriptors=lease.value&&Object.getOwnPropertyDescriptors(lease.value);
 if(!leaseDescriptors||!Object.hasOwn(leaseDescriptors.leaseId??{},'value'))fail('invalid');
 validateHistoryRevisionRequest({protocol:2,generation:descriptors.generation.value,contract:'native-code-history-v1',endpointVersion:1,kind:'history.native.request',domain:'code-history',requestId:'reader-context',method:'observe',leaseId:leaseDescriptors.leaseId.value,params:{}},binding);
 const bound=freeze(structuredClone(binding));validateBinding(bound);
 const codec=createHistoryRevisionTokenCodec({key:randomBytes(32),binding:bound});let closed=false;
 const alive=()=>{if(closed)fail('closing');};
 function capture(input,framing,method){
  alive();assertAdmission();validateHistoryRevisionRequest(input,bound);if(input.method!==method)fail('invalid');
  // No caller-owned field survives the first source/SQLite boundary.
  const request=freeze(structuredClone(input));
  const descriptors=framing&&Object.getOwnPropertyDescriptors(framing);
  if(!descriptors||Reflect.ownKeys(descriptors).length!==2||!['sourceSerial','codeRevision'].every(key=>descriptors[key]?.enumerable&&Object.hasOwn(descriptors[key],'value')))fail('invalid');
  const {sourceSerial,codeRevision}=Object.fromEntries(['sourceSerial','codeRevision'].map(key=>[key,descriptors[key].value]));
  if(!serial(sourceSerial,true)||!serial(codeRevision))fail('invalid');
  return{request,meta:Object.freeze({sourceSerial,codeRevision})};
 }
 function envelope(request,result){return{protocol:2,generation:bound.generation,contract:'native-code-history-v1',endpointVersion:1,kind:'history.native.response',domain:'code-history',requestId:request.requestId,method:request.method,leaseId:bound.lease.leaseId,result};}
 function finish(request,result){alive();const response=envelope(request,result);validateHistoryRevisionResponse(response,request,bound);return response;}
 function preview(message,historyRevision){
  const text=sourceText(message,0);need(typeof message.at==='string'&&message.at.isWellFormed());need(message.turnId===undefined||id(message.turnId));
  const images=message.images??[];need(Array.isArray(images)&&images.length<=20);
  const attachments=images.map(image=>{need(image&&id(image.id)&&typeof image.name==='string'&&image.name.isWellFormed()&&typeof image.mime==='string'&&image.mime.isWellFormed());return{id:image.id,name:prefix(image.name,200),mime:prefix(image.mime,100)};});
  const textPreview=prefix(text,8192),body=codec.sealBody({historyRevision,messageId:message.id,totalUtf16Length:message.textLength});
  return{id:message.id,role:message.role,at:prefix(message.at,100),textPreview,previewIncomplete:textPreview.length<message.textLength,captureTruncated:message.captureTruncated,...body,totalUtf16Length:message.textLength,attachments,...(message.turnId===undefined?{}:{turnId:message.turnId})};
 }
 return Object.freeze({
  readPage(input,framing){
   const {request,meta}=capture(input,framing,'readPage'),{params}=request,expected=params.expectedHistoryRevision,target=bound.lease.targets.find(t=>t.taskId===params.taskId);
   const before=params.cursor===undefined?undefined:codec.openPage(params.cursor,expected).beforeMessageId;
   const scoped=withReadScope(target,expected,scope=>{
    const first=sourcePage(scope.readPage({...(before===undefined?{}:{before}),offset:0,limit:Math.min(50,params.pageSize)}),Math.min(50,params.pageSize));alive();
    let rows=first.messages,frontier=first.before;
    if(frontier!==null&&rows.length<params.pageSize){
     const limit=Math.min(50,params.pageSize-rows.length),older=sourcePage(scope.readPage({before:frontier,offset:0,limit}),limit);alive();
     need(older.total===first.total&&older.coverage===first.coverage&&older.messages.length>0);rows=[...older.messages,...rows];frontier=older.before;
    }
    need(new Set(rows.map(m=>m.id)).size===rows.length);
    const retained=[];let recordsBytes=0,nextCursor=null;
    // Budget a contiguous newest suffix. Only the small envelope is re-encoded.
    for(let i=rows.length-1;i>=0;i--){
     const projected=preview(rows[i],expected),recordBytes=Buffer.byteLength(JSON.stringify(projected),'utf8');
     const candidateCursor=i>0||frontier!==null?codec.sealPage({historyRevision:expected,beforeMessageId:rows[i].id}):null;
     const empty=envelope(request,{...meta,historyRevision:expected,page:{messages:[],nextCursor:candidateCursor,coverage:first.coverage,total:first.total}});
     const bytes=Buffer.byteLength(JSON.stringify(empty),'utf8')+recordsBytes+recordBytes+retained.length+4;
     if(bytes>524288){if(!retained.length)fail('capacity');break;}
     retained.push(projected);recordsBytes+=recordBytes;nextCursor=candidateCursor;
    }
    return{messages:retained.reverse(),nextCursor,coverage:first.coverage,total:first.total};
   });
   return finish(request,{...meta,historyRevision:scoped.historyRevision,page:scoped.page});
  },
  readBody(input,framing){
   const {request,meta}=capture(input,framing,'readBody'),{bodyRef,cursor}=request.params,body=codec.openBody(bodyRef),offset=cursor===undefined?0:codec.openChunk(cursor,bodyRef).offset;
   const scoped=withReadScope(body.target,body.historyRevision,scope=>{
    const page=sourcePage(scope.readPage({messageId:body.messageId,offset,limit:1}),1);alive();
    need(page.messages.length===1&&page.messages[0].id===body.messageId&&page.messages[0].textLength===body.totalUtf16Length);
    const message=page.messages[0],text=prefix(sourceText(message,offset),65536),end=offset+text.length;
    need(body.totalUtf16Length===0?offset===0&&text==='':text.length>0&&end<=body.totalUtf16Length);
    return{text,offset,totalUtf16Length:body.totalUtf16Length,bodyBindingSha256:body.bodyBindingSha256,chunkSha256:createHash('sha256').update(text,'utf8').digest('hex'),nextCursor:end===body.totalUtf16Length?null:codec.sealChunk({bodyRef,offset:end}),captureTruncated:message.captureTruncated,coverage:page.coverage};
   });
   return finish(request,{...meta,historyRevision:scoped.historyRevision,chunk:scoped.page});
  },
  close(){if(!closed){closed=true;codec.close();}},
 });
}
