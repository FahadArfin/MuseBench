import {isDeepStrictEqual} from 'node:util';
import {codeError} from '../shared/native-code-protocol.mjs';
import {mainChat} from '../shared/chat-relations.mjs';
import {queuedSideChatPrompt} from '../shared/queued-prompts.mjs';
import {validateRunOptions} from '../shared/run-options.mjs';
export const SIDE_METHODS=Object.freeze(['code.chat.fork','code.session.recover','code.chat.side','code.queue.side']);
const taskView=task=>Object.fromEntries(['id','projectId','title','mode','archived','baselineRevision','runOptions','chatRelation','promptQueue','goal','recentContext','nativeSession'].map(k=>[k,task[k]]));
const historyView=task=>JSON.parse(JSON.stringify({messages:task.messages,runs:task.runs}));
const graph=state=>state.tasks.filter(t=>t.projectId===state.task?.projectId).map(t=>({id:t.id,projectId:t.projectId,title:t.title,archived:t.archived,chatRelation:t.chatRelation})).sort((a,b)=>a.id.localeCompare(b.id));
// Private, bounded source preimage. The wire projection is display data only;
// it cannot manufacture this review or replace retained attachment metadata.
export function captureOrdinarySideReview(state,selection,draftRevision){
 const task=state.task;if(!task||selection.target?.taskId!==task.id||selection.target.projectId!==task.projectId)return null;
 const source=taskView(task),ancestry=graph(state),draft=state.drafts?.[task.projectId+':'+task.id]??null,root=state.projects.find(p=>p.id===task.projectId)?.root;
 if(Buffer.byteLength(JSON.stringify([source,ancestry,draft]))>512*1024)return null;
 const parent=mainChat(task,state.tasks);
 const history=historyView(task);const localHistory=Buffer.byteLength(JSON.stringify([source,ancestry,draft,history]))<=512*1024?history:null;
 return structuredClone({localHistory,owner:selection.target,selection:selection.selection,draftRevision,source,ancestry,draft,root,parent:{id:parent.id,title:parent.title}});
}
export function assertOrdinarySideReview(method,p,review,state,selection,draftRevision){
 const stale=()=>{throw codeError('stale','Reload the selected chat or saved queue before creating a linked side chat.');};
 if(!SIDE_METHODS.includes(method)||!review||typeof review.assertCurrent!=='function'||review.assertCurrent()===false)stale();
 const task=state.task;
 if(!task||(method!=='code.session.recover'&&p.taskId!==review.owner.taskId)||p.target.taskId!==review.owner.taskId||p.target.projectId!==review.owner.projectId||selection.selection!==review.selection||selection.target?.taskId!==review.owner.taskId||selection.target.projectId!==review.owner.projectId||p.expected.selection!==review.selection||review.draftRevision!==undefined&&review.draftRevision!==draftRevision||!isDeepStrictEqual(taskView(task),review.source)||!isDeepStrictEqual(graph(state),review.ancestry)||!isDeepStrictEqual(state.drafts?.[task.projectId+':'+task.id]??null,review.draft)||state.projects.find(p=>p.id===task.projectId)?.root!==review.root)stale();
 if(state.executionAdmission?.policy!=='ordinary-code-only-v1'||state.executionAdmission.automaticQueue!==false||task.archived||!['manual','muse'].includes(task.mode)||task.queuePaused!==true||state.runtime?.permissionVerified||state.runtime?.pending||state.runtime?.cleanup!=='confirmed'||state.workActivity?.length||task.goal?.driver?.armed)throw codeError('unavailable','Pause local work and use an active disconnected chat before creating its side chat.');
 if(['code.chat.fork','code.session.recover'].includes(method)){
  if(!review.localHistory||!isDeepStrictEqual(review.localHistory,historyView(task)))stale();
  if(task.forkReceipts?.some(r=>r.status!=='released')||task.promptQueue?.some(r=>['sending','unknown'].includes(r.delivery)))throw codeError('unavailable','Resolve the retained native or queued outcome before changing its local context.');
  if(method==='code.chat.fork'&&(task.nativeSession||p.messageId!==undefined))throw codeError('unavailable','Only the retained window of a disconnected local conversation can be forked here.');
  if(method==='code.session.recover'&&(p.choice!=='fresh'||task.nativeSession&&task.nativeSession.transport!=='exec'))throw codeError('unavailable','Only fresh local exec context recovery is supported here.');
  return null;
 }
 if(method==='code.chat.side'){if(p.text!==undefined)throw codeError('invalid','A fresh linked side chat starts with an empty draft.');return null;}
 const item=queuedSideChatPrompt(task,p),allowed=['id','revision','text','mode','files','images','annotations','runOptions','at','updatedAt','delivery','requiredChecks'];
 if(Object.keys(item).some(k=>!allowed.includes(k))||item.handoff||!['chat','plan'].includes(item.mode)||item.runOptions!==undefined&&!isDeepStrictEqual(item.runOptions,validateRunOptions(item.runOptions)))throw codeError('unavailable','This queued entry has metadata that must remain in its original chat.');
 return item;
}
export function sidePostimage(method,p,review,before,after,sourceTask){
 if(['code.chat.fork','code.session.recover'].includes(method)){
  const task=after.task,prior=review.source,id=p.target.taskId;
  if(!task||after.runtime.permissionVerified||after.runtime.cleanup!=='confirmed'||!isDeepStrictEqual(after.drafts?.[p.target.projectId+':'+id]??null,review.draft))return null;
  if(method==='code.session.recover'){
   if(task.id!==id||task.nativeSession!==null||!isDeepStrictEqual(taskView(task),{...prior,nativeSession:null})||!isDeepStrictEqual(historyView(task),review.localHistory))return null;
   return {taskId:id,choice:'fresh',sessionId:null};
  }
  if(!sourceTask||!isDeepStrictEqual(taskView(sourceTask),prior)||!isDeepStrictEqual(historyView(sourceTask),review.localHistory)||before.tasks.some(t=>t.id===task.id)||task.projectId!==prior.projectId||task.mode!==prior.mode||task.nativeSession||task.forkedFrom!==id||task.chatRelation?.kind!=='fork'||task.chatRelation.context!=='retained'||task.chatRelation.parentTaskId!==id||task.chatRelation.parentTitle!==prior.title||task.promptQueue.length||after.drafts?.[task.projectId+':'+task.id])return null;
  const original=review.localHistory.messages.filter(m=>m.role!=='system'),copied=task.messages.filter(m=>m.role!=='system');
  if(original.length!==copied.length||new Set(copied.map(m=>m.id)).size!==copied.length)return null;
  for(let i=0;i<original.length;i++){const m=original[i],r=copied[i],expected={role:m.role,text:m.text,contextTruncated:m.contextTruncated===true,at:m.at,sources:m.sources,files:m.files,images:m.images,annotations:m.annotations,outcome:review.localHistory.runs?.find(run=>run.promptId===(m.turnId??m.id))?.status??m.outcome};const {id:childId,...body}=r;if(original.some(row=>row.id===childId)||!isDeepStrictEqual(body,JSON.parse(JSON.stringify(expected))))return null;}
  return {projectId:task.projectId,taskId:task.id,sourceTaskId:id,relation:'fork'};
 }
 const child=after.task,source=after.tasks.find(t=>t.id===p.taskId),parent=review?.parent;
 if(!review||!child||before.tasks.some(t=>t.id===child.id)||child.projectId!==p.target.projectId||child.nativeSession||child.chatRelation?.kind!=='side'||child.chatRelation.context!=='fresh'||child.chatRelation.parentTaskId!==parent.id||child.chatRelation.parentTitle!==parent.title||child.messages.length!==0||child.promptQueue.length!==0||!source||source.projectId!==p.target.projectId||after.runtime.permissionVerified||!isDeepStrictEqual(after.drafts?.[p.target.projectId+':'+p.taskId]??null,review.draft))return null;
 const expectedSource={...review.source,promptQueue:method==='code.queue.side'?review.source.promptQueue.filter(row=>row.id!==p.id):review.source.promptQueue};
 if(child.mode!==review.source.mode||!sourceTask||!isDeepStrictEqual(taskView(sourceTask),expectedSource)||method==='code.queue.side'&&(!sourceTask.queuePaused||!sourceTask.queueHold))return null;
 const draft=after.drafts?.[child.projectId+':'+child.id]??null;
 if(method==='code.chat.side'){if(draft!==null||!isDeepStrictEqual(child.runOptions,validateRunOptions(review.source.runOptions)))return null;}
 else{const row=review.source.promptQueue.find(r=>r.id===p.id);if(!row||!draft||draft.text!==row.text||draft.mode!==(row.mode??'chat')||!isDeepStrictEqual(draft.files,row.files??[])||!isDeepStrictEqual(draft.images,row.images??[])||!isDeepStrictEqual(draft.annotations,row.annotations??[])||!isDeepStrictEqual(child.runOptions,validateRunOptions(row.runOptions??review.source.runOptions)))return null;}
 return {projectId:child.projectId,taskId:child.id,sourceTaskId:p.taskId,relation:'side'};
}
