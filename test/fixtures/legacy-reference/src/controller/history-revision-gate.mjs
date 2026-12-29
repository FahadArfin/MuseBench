// Private source-owner bookkeeping. SQL remains on the existing controller connection.
// These classifications describe audited bodies, never caller-provided outcomes.
const classification=new Map([
 ['controller_task','history'],['controller_persist','history'],['delete_archived_chat','history'],
 ['recent_context_dispatch','history'],['move_chat','history'],['queued_side_chat','history'],
 ['checkpoint_accept','history'],['conversation_import','history'],['remove_import','history'],
 ['transfer_code_draft','nonhistory'],['prompt_shelf_change','nonhistory'],['source_reference_lock','nonhistory'],
]);
const error=code=>Object.assign(Error('History revision is unavailable for this read.'),{code});
const same=(a,b)=>a.storeGeneration===b.storeGeneration&&a.taskId===b.taskId&&a.taskRevision===b.taskRevision&&a.databaseEpoch===b.databaseEpoch;
export function createHistoryRevisionGate(history){
 const stack=[],owned=new WeakMap();let broken=false;
 function fence(){broken=true;history.invalidateRevisionObservations('write-outcome-unknown');}
 function active(token){return token&&owned.has(token)&&stack.at(-1)===token;}
 function enter(name,sql){
  const token=Object.freeze({});
  if(!classification.has(name)||stack.length>=64)fence();
  // Pending before calling SQLite also prevents a reentrant read inside entry.
  if(!broken){owned.set(token,classification.get(name));stack.push(token);}
  try{sql();return token;}catch(failure){fence();throw failure;}
 }
 function complete(token,sql){
  if(!broken&&!active(token))fence();
  try{const result=sql();if(!broken)stack.pop();return result;}
  catch(failure){fence();throw failure;}
 }
 function rollback(token,sql){
  const valid=active(token),kind=valid?owned.get(token):null;
  if(!valid||kind==='history')fence(); // Must precede the first rollback attempt.
  let confirmed=false;
  try{const result=sql();confirmed=true;if(!broken)stack.pop();return result;}
  finally{if(!confirmed||kind==='history')fence();}
 }
 function observe(taskId){
  const stamp=history.observeTaskRevision(taskId);
  if(stamp.status==='unknown')return stamp;
  const {taskRevision,...base}=stamp;
  if(broken)return Object.freeze({...base,status:'unknown',reason:'write-outcome-unknown'});
  if(stack.length)return Object.freeze({...base,status:'pending',reason:'history-transaction-unsettled'});
  return stamp;
 }
 function current(taskId){const stamp=observe(taskId);if(stamp.status!=='current')throw error(stamp.status==='pending'?'HISTORY_REVISION_PENDING':'HISTORY_REVISION_UNKNOWN');return stamp;}
 function read(taskId,work){
  const before=current(taskId),page=work();
  if(page&&typeof page.then==='function')throw error('HISTORY_REVISION_ASYNC');
  const after=current(taskId);if(!same(before,after))throw error('HISTORY_REVISION_CHANGED');
  return{page,historyRevision:after};
 }
 function catalogStamp(){
  if(broken||stack.length)return null;
  return history.catalogStamp();
 }
 return Object.freeze({enter,complete,rollback,observe,read,catalogStamp});
}
