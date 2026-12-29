import {codeError} from './native-code-protocol.mjs';
import {MAX_IMAGE_BYTES} from './code-images.mjs';
import {revision as validateRevision} from './native-host-protocol.mjs';

export const draftImageAttachMethod='code.draft.image.attach';
export const draftFileListMethod='code.draft.files.list';
export const draftFileAttachMethod='code.draft.files.attach';
export const draftFilePageSize=16;
export const draftAttachmentRemovalMethod='code.draft.attachment.remove';
export const draftAttachmentFields=Object.freeze({file:'files',image:'images',browser:'annotations'});
const boundedId=value=>typeof value==='string'&&value.length>0&&value.length<=200;
const exact=(value,keys)=>value&&typeof value==='object'&&!Array.isArray(value)
 &&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
const unsafeText=/[\x00-\x1f\x7f-\x9f\u200e\u200f\u202a-\u202e\u2066-\u2069]/u;
const reviewId=/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/;

function validateDraftBinding(params){
 if(!exact(params.owner,['projectId','taskId'])||!boundedId(params.owner.projectId)
  ||params.owner.taskId!==null&&!boundedId(params.owner.taskId)
  ||typeof params.selection!=='string'||!params.selection||params.selection.length>4096){
  throw codeError('invalid','Invalid selected draft.');
 }
 validateRevision(params.draftRevision);
}

export function draftContextRelativePath(value){
 return typeof value==='string'&&value.length>0&&value.length<=1024
  &&!/[\x00-\x1f\x7f-\x9f\u200e\u200f\u202a-\u202e\u2066-\u2069:\\]/u.test(value)
  &&value.split('/').every(part=>part!==''&&part!=='.'&&part!=='..');
}

export function validateDraftFileList(params){
 const keys=['owner','selection','draftRevision','offset'];
 const searching=params&&Object.hasOwn(params,'query');
 if(!exact(params,searching?[...keys,'query']:keys)
  ||searching&&(typeof params.query!=='string'||params.query.length>200||unsafeText.test(params.query))
  ||!Number.isSafeInteger(params.offset)||params.offset<0||params.offset>=4096||params.offset%draftFilePageSize!==0){
  throw codeError('invalid','Invalid context file page.');
 }
 validateDraftBinding(params);
}
export function validateDraftFileAttach(params){
 const keys=['owner','selection','draftRevision','file'];
 const reviewed=params&&Object.hasOwn(params,'reviewId');
 if(!exact(params,reviewed?[...keys,'reviewId']:keys)||!exact(params.file,['path','hash'])
  ||reviewed&&(typeof params.reviewId!=='string'||params.reviewId.length!==36||!reviewId.test(params.reviewId))
  ||!draftContextRelativePath(params.file.path)||typeof params.file.hash!=='string'||!/^[a-f0-9]{64}$/.test(params.file.hash)){
  throw codeError('invalid','Invalid reviewed context file.');
 }
 validateDraftBinding(params);
}

export function validateDraftImageAttach(params){
 if(!exact(params,['owner','selection','draftRevision','name','bytes','sha256'])
  ||typeof params.name!=='string'||!params.name||Buffer.byteLength(params.name)>240
  ||params.name.startsWith('.')||/[. ]$/.test(params.name)
  ||/[\x00-\x1f\x7f-\x9f\u200e\u200f\u202a-\u202e\u2066-\u2069<>:"/\\|?*]/u.test(params.name)
  ||!/\.(png|jpg|jpeg|webp)$/i.test(params.name)
  ||!Number.isSafeInteger(params.bytes)||params.bytes<1||params.bytes>MAX_IMAGE_BYTES
  ||typeof params.sha256!=='string'||!/^[a-f0-9]{64}$/.test(params.sha256)){
  throw codeError('invalid','Invalid selected image.');
 }
 validateDraftBinding(params);
}

export function validateDraftAttachmentRemoval(params){
 if(!exact(params,['owner','selection','draftRevision','kind','index'])
  ||typeof params.kind!=='string'||!Object.hasOwn(draftAttachmentFields,params.kind)
  ||!Number.isSafeInteger(params.index)||params.index<0||params.index>=20){
  throw codeError('invalid','Invalid saved draft attachment.');
 }
 validateDraftBinding(params);
}
