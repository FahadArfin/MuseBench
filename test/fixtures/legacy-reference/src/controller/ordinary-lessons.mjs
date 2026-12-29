import {proposeLesson,decideLesson} from '../shared/project-lessons.mjs';
import {isDeepStrictEqual} from 'node:util';
import {codeError,CODE_PAGE_BYTES} from '../shared/native-code-protocol.mjs';
import {projectSummary} from '../compat/rust-code-projection.mjs';
export const ordinaryLessonFence=Symbol('reviewed original lesson');
const complete=v=>!v||typeof v!=='object'||v.kind!=='contentRef'&&v.truncated!==true&&Object.values(v).every(complete);
const original=(state,owner)=>{const p=state.projects.find(p=>p.id===owner?.projectId);return p?{id:p.id,root:p.root,instructions:p.instructions??'',lessons:structuredClone(p.lessons??[]),taskRevision:state.task?.id===owner.taskId?state.task.revision:null}:null;};
export function captureLessonProject(state,selection,rows){
 const p=state.projects.find(p=>p.id===selection.target?.projectId),row=rows?.find(p=>p.id===selection.target?.projectId),source=original(state,selection.target);
 if(!p||!row||!complete(row)||!isDeepStrictEqual(row,projectSummary(p))||Buffer.byteLength(JSON.stringify(source))>CODE_PAGE_BYTES)return null;
 return{selection:structuredClone(selection),source};
}
export function readLessonMessage(read,taskId,messageId){
 const page=read({taskId,messageId,offset:0,limit:1}),row=page.messages?.[0];
 if(page.coverage==='imported'||page.messages?.length!==1||row?.id!==messageId||typeof row.text!=='string'||row.textLength!==row.text.length||row.text.length>12000||!row.text.trim()||row.captureTruncated===true||Buffer.byteLength(JSON.stringify(row))>CODE_PAGE_BYTES)throw codeError('unavailable','Read a complete saved source message of at most 12000 characters.');
 return structuredClone(row);
}
export function assertLessonReview(method,p,review,state,selection,read){
 if(!review||review.assertCurrent()!==true||!isDeepStrictEqual(review.selection,selection)||!isDeepStrictEqual(p.target,selection.target)||p.expected.selection!==selection.selection||p.projectId!==p.target.projectId||!isDeepStrictEqual(review.source,original(state,selection.target)))throw codeError('stale','Reload the original project instructions and lessons before changing a lesson.');
 if(method==='code.lesson.propose'){
  if(p.taskId!==p.target.taskId||!review.message||review.message.id!==p.messageId||!isDeepStrictEqual(review.message,readLessonMessage(read,p.taskId,p.messageId)))throw codeError('stale','Review the complete selected saved source message again.');
 }else if(!review.source.lessons.some(row=>row.id===p.id))throw codeError('stale','Review the selected original lesson again.');
 const trial=structuredClone(review.source);try{if(method==='code.lesson.propose')proposeLesson(trial,{...p,id:'review-only'});else decideLesson(trial,p.id,p.decision);}catch{throw codeError('conflict','The original lesson rules reject this change. Review current instructions and lesson status.');}
}
