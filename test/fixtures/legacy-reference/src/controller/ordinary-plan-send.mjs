import {isDeepStrictEqual} from 'node:util';
import {codeError} from '../shared/native-code-protocol.mjs';

export function assertOrdinaryComposerSend(params,review,state,selection,revision,mode){
 const {target,expected,text}=params,task=state.task,draft=state.drafts?.[target.projectId+':'+target.taskId];
 if(!review||review.assertCurrent()!==true||selection.selection!==expected.selection||review.selection!==expected.selection||
    !isDeepStrictEqual(selection.target,target)||!isDeepStrictEqual(review.owner,target)||revision!==review.draftRevision||
    !draft||!isDeepStrictEqual(draft,review.draft)||!isDeepStrictEqual(task?.runOptions,review.settings.runOptions))
  throw codeError('stale','Review the selected draft and its current run options.');
 if(!task||task.id!==target.taskId||task.projectId!==target.projectId||task.mode!=='muse'||state.activeProject?.id!==target.projectId||
    state.executionAdmission?.policy!=='ordinary-code-only-v1'||task.archived||task.goal?.driver?.armed||task.validationRun?.status==='running'||
    task.nativeSession&&task.nativeSession.status!=='ready'||task.executionReceipts?.some(row=>row.phase!=='settled'||row.result==='unknown'))
  throw codeError('unavailable','Select a ready Muse chat with a confirmed execution history.');
 if(!text.trim()||text!==draft.text||params.mode!==mode||draft.mode!==mode||
    ['files','images','annotations'].some(key=>params[key]?.length||draft[key]?.length))
  throw codeError('invalid','Submit the exact reviewed text-only draft in the selected mode.');
}
