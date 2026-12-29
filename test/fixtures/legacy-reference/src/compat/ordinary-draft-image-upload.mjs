import {codeImageMime} from '../controller/code-images.mjs';
import {MAX_IMAGES} from '../shared/code-images.mjs';
import {draftImageAttachMethod,validateDraftImageAttach} from '../shared/ordinary-draft-attachment.mjs';
import {NATIVE_FILE_CHUNK_BYTES} from './native-file-transfer.mjs';
import {imageMarks} from '../shared/image-annotations.mjs';
import {isDeepStrictEqual} from 'node:util';
import {createHash,randomUUID} from 'node:crypto';

const exact=(value,keys)=>value&&typeof value==='object'&&!Array.isArray(value)
 &&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
const fail=(code)=>Object.assign(Error('Ordinary selected image unavailable.'),{code});
const stale=()=>fail('stale');
const matchingMime=(name,mime)=>{
 const extension=name.slice(name.lastIndexOf('.')+1).toLowerCase();
 return extension==='png'?mime==='image/png':extension==='webp'?mime==='image/webp':mime==='image/jpeg';
};

// One retained Windows CodeImage selection at a time, on the authenticated
// ordinary source pipe. A client can supply a basename and bytes, never a path.
export function createOrdinaryDraftImageUpload({generation,source,openTransfer,assertCurrent,authorize,
 acquireOperation,assertOperation,commitResponse,releaseOperation,dispatch,leaseImportedImage,mutationBlocked,markUnknown}){
 let active,busy=false,transfer,closed=false,cleanupUnknown=false,timer;
 function clearPages(stage){stage.pages?.data.fill(0);stage.pages=null;}
 const matches=params=>{
  const selected=source.readCodeSelection(),{owner,selection,draftRevision}=params;
  return selected.target?.projectId===owner.projectId&&selected.target?.taskId===owner.taskId
   &&selected.selection===selection&&source.readCodeDraftRevision(owner)===draftRevision;
 };
 const current=stage=>!closed&&active===stage&&stage.live&&matches(stage.params);
 async function cleanup(stage){
  if(active!==stage)return;
  active=undefined;stage.live=false;clearPages(stage);clearTimeout(timer);timer=undefined;
  try{
   try{await stage.pendingImage?.release();}
   finally{
    try{if(stage.asset&&(await stage.asset.release()).cleanup!=='confirmed')throw fail('unknown');}
    finally{if((await transfer.revoke(stage.cap)).cleanup!=='confirmed')throw fail('unknown');}
   }
  }
  catch{cleanupUnknown=true;throw fail('unknown');}
 }
 async function expire(stage){
  if(active!==stage)return;
  stage.live=false;
  if(busy){timer=setTimeout(()=>void expire(stage),1000);timer.unref?.();return;}
  try{await cleanup(stage);}catch{markUnknown();}
 }
 async function close(){
  closed=true;clearTimeout(timer);timer=undefined;
  if(active)await cleanup(active);
  if(transfer)await transfer.close();
  if(cleanupUnknown)throw fail('unknown');
 }
 async function seal(stage){
  if(!stage.asset){
   const sealed=await transfer.finish(stage.cap,{transferId:stage.transferId});
   stage.asset=await transfer.claimCodeFile(stage.cap,{grant:sealed.grant,purpose:'codeImage'});
  }
  return stage.asset;
 }
 async function importStaged(params,lease,publish){
  const stage=active;
  if(busy||closed||cleanupUnknown||mutationBlocked()||!stage||!current(stage)||stage.annotation||stage.pendingImage
    ||stage.transferId!==params.assetCapability||stage.params.name!==params.name||!isDeepStrictEqual(stage.params.owner,params.owner))throw stale();
  const assertReview=()=>{if(!current(stage)||mutationBlocked()||assertOperation(lease)!==true)throw stale();};
  const check=async()=>{await assertCurrent();await authorize(params.owner.projectId);await assertCurrent();assertReview();};
  busy=true;
  try{
   await check();
   const asset=await seal(stage),bytes=await asset.readImageBytes();
   try{
    const mime=codeImageMime(bytes);
    if(asset.sha256!==stage.params.sha256||asset.name!==params.name||bytes.length!==stage.params.bytes||!mime||!matchingMime(params.name,mime))throw fail('invalid');
    await check();
    stage.pendingImage=await leaseImportedImage({owner:params.owner,name:params.name,dataUrl:'data:'+mime+';base64,'+bytes.toString('base64')},assertReview);
    const image=stage.pendingImage.image;
    if(image.id!==asset.sha256||image.bytes!==bytes.length||image.mime!==mime||image.name!==params.name.slice(0,160))throw fail('unknown');
    await check();
    return publish({...image,name:image.name.toWellFormed()});
   }finally{bytes.fill(0);}
  }catch(error){
   try{await cleanup(stage);}catch{markUnknown();throw fail('unknown');}
   throw error;
  }finally{busy=false;}
 }
 // The unattached receipt confers reads only while its one-minute picker
 // lease is live. Cursors are one-shot and are retired with the selected file.
 async function readPending(params){
  const stage=active,image=stage?.pendingImage?.image;
  if(!image||params.projectId!==stage.params.owner.projectId||!isDeepStrictEqual({...image,name:image.name.toWellFormed()},params.image))return null;
  const assertPreview=()=>{if(!current(stage)||cleanupUnknown||mutationBlocked())throw stale();};
  if(busy)throw fail('unavailable');
  assertPreview();
  if(params.cursor&&stage.pages?.cursor!==params.cursor)throw stale();
  busy=true;
  try{
   await assertCurrent();await authorize(params.projectId);await assertCurrent();assertPreview();
   if(!params.cursor){
    clearPages(stage);
    const data=await stage.asset.readImageBytes();
    stage.pages={data,offset:0,hash:createHash('sha256').update(JSON.stringify({mime:image.mime,base64:data.toString('base64')})).digest('hex')};
   }
   assertPreview();
   const page=stage.pages,offset=page.offset,end=Math.min(image.bytes,offset+65536);
   const nextCursor=end<image.bytes?randomUUID():null;
   const value={kind:'imageChunk',imageId:image.id,hash:page.hash,mime:image.mime,offset,totalBytes:image.bytes,
    base64:page.data.subarray(offset,end).toString('base64'),nextCursor};
   page.offset=end;page.cursor=nextCursor;
   if(!nextCursor)clearPages(stage);
   return {value,assertPreview};
  }catch(error){clearPages(stage);throw error;}finally{busy=false;}
 }
 async function request(requestId,input){
  const response=result=>({protocol:1,kind:'ordinary-draft-image-upload-response',generation,requestId,
   method:draftImageAttachMethod,result});
  const rejected=code=>response({outcome:'rejected',code});
  if(closed||busy)return rejected('unavailable');
  if(cleanupUnknown||mutationBlocked())return response({outcome:'unknown'});
  busy=true;let stage,lease,dispatched=false;
  try{
   if(input?.phase==='begin'||input?.phase==='beginAnnotation'){
    const {phase,...provided}=input;
    let annotation;
    if(phase==='beginAnnotation'){
     const {index,imageId,marks,...rest}=provided;
     if(!Number.isSafeInteger(index)||index<0||index>=4||typeof imageId!=='string'||!/^[a-f0-9]{64}$/.test(imageId))throw fail('invalid');
     const validated=imageMarks(marks);if(!isDeepStrictEqual(validated,marks))throw fail('invalid');
     annotation={index,imageId,marks:validated};
     for(const key of ['index','imageId','marks'])delete provided[key];
    }
    const params=provided;
    validateDraftImageAttach(params);
    await assertCurrent();
    if(!matches(params))throw stale();
    if(active){
     if(current(active))return rejected('unavailable');
     await cleanup(active);
    }
    await authorize(params.owner.projectId);
    if(!matches(params))throw stale();
    const {owner,sha256,name,bytes}=params,key=owner.projectId+':'+(owner.taskId??'new');
    const images=source.getState().drafts?.[key]?.images??[];
    if(!Array.isArray(images)||(!annotation&&images.length>=MAX_IMAGES))return rejected('capacity');
    if(annotation&&images[annotation.index]?.id!==annotation.imageId)throw stale();
    if(images.some((image,index)=>image.id===sha256&&(!annotation||index!==annotation.index)))return rejected('duplicate');
    transfer??=await openTransfer();
    const row={params,annotation:annotation?{...annotation,image:structuredClone(images[annotation.index])}:null,live:true};
    const cap=transfer.registerCode({generation,ownerId:'native-code-1',windowId:'ordinary-draft-image',
     documentEpoch:0,sourceRevision:params.draftRevision,itemId:owner.taskId},()=>current(row));
    row.cap=cap;stage=row;active=row;
    const result=await transfer.begin(cap,{purpose:'codeImage',name,sha256,totalBytes:bytes});
    if(!current(row))throw stale();
    row.transferId=result.transferId;
    timer=setTimeout(()=>void expire(row),60000);timer.unref?.();
    return response({outcome:'begun',transferId:row.transferId});
   }
   const chunk=input?.phase==='chunk';
   if(!exact(input,chunk?['phase','transferId','offset','data']:['phase','transferId'])
    ||!['chunk','attach','cancel'].includes(input.phase)
    ||typeof input.transferId!=='string'||input.transferId!==active?.transferId)return rejected('stale');
   stage=active;
   if(input.phase==='cancel'){
    await cleanup(stage);return response({outcome:'cancelled'});
   }
   await assertCurrent();
   if(!current(stage))throw stale();
   if(chunk){
    if(!Number.isSafeInteger(input.offset)||input.offset<0||typeof input.data!=='string'
     ||input.data.length>Math.ceil(NATIVE_FILE_CHUNK_BYTES/3)*4)throw fail('invalid');
    const {offset}=await transfer.chunk(stage.cap,{transferId:stage.transferId,offset:input.offset,data:input.data});
    return response({outcome:'chunk',offset});
   }
   const params=stage.params;
   await authorize(params.owner.projectId);
   if(!current(stage))throw stale();
   lease=await acquireOperation({requestId,method:draftImageAttachMethod,params});
   if(!lease||assertOperation(lease)!==true||!current(stage))throw stale();
   const asset=await seal(stage);
   let outcome;
   {
    const bytes=await asset.readImageBytes();
    try{
     const mime=codeImageMime(bytes);
     if(!mime||(!stage.annotation&&!matchingMime(params.name,mime))||(stage.annotation&&mime!=='image/png')||asset.name!==params.name||asset.sha256!==params.sha256||bytes.length!==params.bytes){
      throw fail('invalid');
     }
     if(!current(stage))throw stale();
     dispatched=true;
     outcome=await dispatch({requestId,params},lease,()=>current(stage),
      ()=>`data:${mime};base64,${bytes.toString('base64')}`,stage.annotation);
    }finally{bytes.fill(0);}
   }
   await cleanup(stage);
   if(outcome.dispatch==='not-started'){
    const code=outcome.error?.code;
    return rejected(code==='capacity'?'capacity':code==='conflict'?'duplicate':code==='invalid'?'invalid':'stale');
   }
   if(outcome.outcome!=='applied')throw fail('unknown');
   await assertCurrent();await authorize(params.owner.projectId);
   const result=response({outcome:'applied'});
   if(commitResponse(lease,result)!==true)throw fail('unknown');
   return result;
  }catch(error){
   if(stage)try{await cleanup(stage);}catch{cleanupUnknown=true;}
   if(dispatched||cleanupUnknown||error?.code==='unknown'){
    markUnknown();return response({outcome:'unknown'});
   }
   return rejected(error?.code==='stale'?'stale':error?.code==='unavailable'?'unavailable':'invalid');
  }finally{
   if(lease)releaseOperation(lease);
   busy=false;
  }
 }
 return Object.freeze({request,importStaged,readPending,close});
}
