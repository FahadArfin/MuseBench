import {isDeepStrictEqual} from 'node:util';
import {codeError} from '../shared/native-code-protocol.mjs';

export function assertOrdinaryJournalSend(params,review,state,selection,draftRevision){
 const {target,expected,text}=params;
 const task=state.task,draft=state.drafts?.[target.projectId+':'+target.taskId];
 if(!review||review.assertCurrent()!==true||review.owner.projectId!==target.projectId||review.owner.taskId!==target.taskId||
    review.selection!==expected.selection||selection.selection!==expected.selection||selection.target?.taskId!==target.taskId||
    selection.target?.projectId!==target.projectId||review.draftRevision!==draftRevision||!draft||!isDeepStrictEqual(draft,review.draft)){
  throw codeError('stale','Review the selected saved draft before adding it to the task journal.');
 }
 if(state.executionAdmission?.policy!=='ordinary-code-only-v1'||state.activeProject?.id!==target.projectId||!task||
    task.projectId!==target.projectId||task.id!==target.taskId||!['manual','demo'].includes(task.mode)||task.archived||task.nativeSession||
    task.validationRun?.status==='running'||task.goal?.driver?.armed){
  throw codeError('unavailable','Select an idle local manual or demo task.');
 }
 if(!text.trim()||draft.text!==text||(params.mode??'chat')!=='chat'||(draft.mode??'chat')!=='chat'||
    ['files','images','annotations'].some(field=>params[field]?.length||draft[field]?.length)){
  throw codeError('invalid','The local journal requires the exact saved text-only chat draft.');
 }
}
