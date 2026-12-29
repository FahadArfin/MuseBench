import {isDeepStrictEqual} from 'node:util';
import {codeError} from '../shared/native-code-protocol.mjs';
import {validateRunOptions} from '../shared/run-options.mjs';

const fields=new Set(['id','revision','text','mode','files','images','annotations','runOptions','at','updatedAt','delivery','requiredChecks']);
const stale=()=>codeError('stale','Read the selected queue and review its first Plan again.');

// Text and settings must have actually fit in the public review response.
export function isFullyReviewedQueueHead(source,projection){
 return !!source&&!!projection&&source.id===projection.id&&(source.revision??0)===(projection.revision??0)&&
  projection.mode===source.mode&&typeof projection.text==='string'&&projection.text===source.text&&
  isDeepStrictEqual(source.runOptions,projection.runOptions);
}

export function reviewQueuedPlan(params,review,state,selection){
 const {task}=state;
 const head=review?.items?.[0];
 if(!review||review.assertCurrent()===false||!head||!isDeepStrictEqual(selection.target,params.target)||
    !isDeepStrictEqual(review.owner,params.target)||selection.selection!==params.expected.selection||review.selection!==selection.selection||
    task?.id!==params.taskId||params.taskId!==params.target.taskId||task.projectId!==params.target.projectId||
    head.id!==params.id||(head.revision??0)!==params.expectedRevision||!isDeepStrictEqual(task.promptQueue,review.items))throw stale();
 const options=validateRunOptions(head.runOptions);
 if(task.mode!=='muse'||task.archived||task.goal?.driver?.armed||task.validationRun?.status==='running'||
    task.nativeSession&&task.nativeSession.status!=='ready'||state.executionAdmission?.policy!=='ordinary-code-only-v1'||
    task.queueHold!==true||task.queuePaused!==true||head.mode!=='plan'||!['ready',undefined].includes(head.delivery)||
    typeof head.text!=='string'||!head.text.trim()||head.text.length>16000||Object.keys(head).some(key=>!fields.has(key))||
    ['files','images','annotations','requiredChecks'].some(key=>head[key]!==undefined&&(!Array.isArray(head[key])||head[key].length))||
    !isDeepStrictEqual(options,head.runOptions))throw codeError('unavailable','The first item must be a paused, reviewed, text-only Plan with saved run options.');
 return {id:head.id,revision:params.expectedRevision,text:head.text,options,
  // Original deliverQueued persists the sending marker before composing the prompt.
  assertSending(task){
   if(!task.queuePaused||!task.queueHold||
      !isDeepStrictEqual(task.promptQueue,[{...head,delivery:'sending'},...review.items.slice(1)]))throw stale();
  },
  assertSettled(task){
   if(!task.queuePaused||!task.queueHold||!isDeepStrictEqual(task.promptQueue,review.items.slice(1)))throw stale();
  }};
}
