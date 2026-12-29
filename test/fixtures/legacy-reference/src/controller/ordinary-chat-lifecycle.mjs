import {isDeepStrictEqual} from 'node:util';
import {codeError,CODE_PAGE_BYTES} from '../shared/native-code-protocol.mjs';
import {projectCodeSection} from '../compat/rust-code-projection.mjs';
export const ordinaryDeleteGuard=Symbol('reviewed selected local deletion');
const complete=v=>!v||typeof v!=='object'||v.kind!=='contentRef'&&v.truncated!==true&&Object.values(v).every(complete);
const attachments=v=>v&&typeof v==='object'&&(Object.entries(v).some(([k,c])=>['files','images','annotations'].includes(k)&&Array.isArray(c)&&c.length>0||attachments(c)));
const normalizeTask=t=>{const {updatedAt,queuePaused,queueHold,reviewUsage,executionReceipts,...rest}=t;return rest;};
// This first local lane deliberately excludes linked/executed/imported chats and
// secondary stores that cannot be fully reviewed in the existing summary wire.
export function localDeletionState(state,selection,{history,shelfCount,historyRevision,allTasks=state.tasks,availabilityOnly=false}){
 const t=state.task,p=state.activeProject,owner=selection.target,draft=state.drafts?.[t?.projectId+':'+t?.id]??null;
 if(state.executionAdmission?.policy!=='ordinary-code-only-v1'||!t||!p||owner?.taskId!==t.id||owner.projectId!==t.projectId||p.id!==t.projectId||t.mode!=='manual'||state.runtime?.permissionVerified||state.runtime?.pending||state.runtime?.cleanup!=='confirmed'||state.workActivity?.length||t.nativeSession||t.chatRelation||t.goal||t.reviewContract||t.sourceTaskId||t.imported||t.importSource||t.forkReceipts?.length||t.reviewChildren?.length||t.runs?.length||t.check||t.acceptedRevision||t.shellResults?.length||t.checkReceipts?.length||t.executionReceipts?.length||t.promptQueue?.length||shelfCount||state.checkpoints?.some(c=>c.taskId===t.id)||state.activityInbox?.some(e=>e.taskId===t.id)||state.codeSchedules?.some(s=>s.spec?.projectId===p.id)||allTasks.some(row=>row.id!==t.id&&(row.chatRelation?.parentTaskId===t.id||row.reviewContract?.parentTaskId===t.id))||state.projects.some(project=>project.lessons?.some(l=>l.sourceTaskId===t.id))||attachments([t,draft]))throw codeError('unavailable','Use the original app for linked, executed, queued, attached, scheduled or retained-capture chats.');
 if(historyRevision?.status!=='current'||!Array.isArray(t.messages)||history.coverage==='imported'||history.total!==t.messages.length||history.total>100||Buffer.byteLength(JSON.stringify([t,draft]))>CODE_PAGE_BYTES)throw codeError('unavailable','This chat exceeds the complete local deletion review.');
 if(draft&&(typeof draft.text!=='string'||draft.text.length>16000||Object.keys(draft).some(k=>!['text','mode','files','images','annotations','updatedAt'].includes(k))))throw codeError('unavailable','The original draft has unsupported metadata.');
 if(availabilityOnly)return true;
 return{selection:structuredClone(selection),project:{id:p.id,root:p.root},task:structuredClone(normalizeTask(t)),draft:structuredClone(draft),history:{total:history.total,revision:structuredClone(historyRevision)}};
}
export function captureDeletionReview(source,response){
 if(!complete(response)||response?.section!=='summary'||response.nextCursor!==null)return null;
 const state=source.getState(),selection=source.readCodeSelection();
 if(!isDeepStrictEqual(response,projectCodeSection(state,selection.target,'summary',undefined)))return null;
 try{return source.readOrdinaryDeletionState();}catch{return null;}
}
export function assertDeletionReview(p,review,current){
 if(!review||review.assertCurrent()!==true||!isDeepStrictEqual(review.record,current)||p.id!==current.selection.target.taskId||p.target.taskId!==p.id||!isDeepStrictEqual(p.target,current.selection.target)||p.expected.selection!==current.selection.selection||p.allowUnarchived!==true||review.historyTotal!==current.history.total)throw codeError('stale','Review the exact selected chat summary, saved draft and saved history before permanent removal.');
}
export function assertActivityReview(p,review,state,selection){
 if(!review||review.assertCurrent()!==true||!isDeepStrictEqual(review.selection,selection)||!isDeepStrictEqual(p.target,selection.target)||p.expected.selection!==selection.selection||!p.ids.length||p.ids.some(id=>{const old=review.rows.find(e=>e.id===id),now=state.activityInbox?.find(e=>e.id===id);return !old||old.taskId!==p.target.taskId||!isDeepStrictEqual(old,now);}))throw codeError('stale','Read the current selected chat activity records before marking them.');
}
