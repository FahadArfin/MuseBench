import {isDeepStrictEqual} from 'node:util';
import {codeError} from '../shared/native-code-protocol.mjs';
import {fileReferences} from '../shared/chat-context.mjs';
import {imageReferences} from '../shared/code-images.mjs';
import {validateBrowserAnnotations} from '../shared/browser-annotations.mjs';
const settings=task=>({mode:task.mode,archived:task.archived,queueEnabled:task.queueEnabled,runOptions:task.runOptions,recentContext:task.recentContext});
const key=owner=>owner.projectId+':'+owner.taskId;
export function captureOrdinaryQueueAddReview(state,owner,selection,draftRevision){
 const task=state.task,draft=state.drafts?.[key(owner)];
 if(!task||task.id!==owner.taskId||task.projectId!==owner.projectId||!draft||Buffer.byteLength(JSON.stringify([draft,task.promptQueue,settings(task)]))>512*1024)return null;
 // Do not consume a legacy draft if the original queue normalizers would lose
 // any of its attachment records or other user-owned, unrecognized fields.
 try{
  if(Object.keys(draft).some(k=>!['text','mode','files','images','annotations','updatedAt'].includes(k))||typeof draft.text!=='string'||!draft.text.trim()||draft.text.length>16000||!['chat','plan'].includes(draft.mode??'chat'))return null;
  if(!isDeepStrictEqual(fileReferences(draft.files),draft.files??[])||!isDeepStrictEqual(imageReferences(draft.images),draft.images??[])||!isDeepStrictEqual(validateBrowserAnnotations(draft.annotations),draft.annotations??[]))return null;
 }catch{return null;}
 return {owner:structuredClone(owner),selection,draftRevision,draft:structuredClone(draft),items:structuredClone(task.promptQueue??[]),settings:structuredClone(settings(task))};
}
export function assertOrdinaryQueueAddReview(p,review,state,selection,draftRevision){
 const stale=()=>{throw codeError('stale','Review the current saved draft and paused queue before adding it.');};
 if(!review||typeof review.assertCurrent!=='function'||review.assertCurrent()===false)stale();
 const task=state.task,owner=review.owner;
 if(!task||state.executionAdmission?.policy!=='ordinary-code-only-v1'||state.executionAdmission.automaticQueue!==false||task.id!==owner.taskId||task.projectId!==owner.projectId||selection.target?.taskId!==owner.taskId||selection.target.projectId!==owner.projectId||selection.selection!==review.selection||p.expected.selection!==review.selection||draftRevision!==review.draftRevision||!isDeepStrictEqual(state.drafts?.[key(owner)],review.draft)||!isDeepStrictEqual(task.promptQueue??[],review.items)||!isDeepStrictEqual(settings(task),review.settings))stale();
 if(task.mode!=='muse'||task.archived||task.queueEnabled===false||(task.promptQueue??[]).length>=5)throw codeError('unavailable','Open an active disconnected Muse chat with an enabled queue and an available slot.');
 if(p.text!==review.draft.text||(p.mode??'chat')!==(review.draft.mode??'chat')||['files','images','annotations','runOptions'].some(k=>p[k]!==undefined))throw codeError('invalid','Only the exact reviewed saved draft may be added; its source-owned attachments and mode are kept.');
}
