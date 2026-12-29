import {hasOrdinaryProjectOrder,ordinarySidebarState} from '../controller/ordinary-sidebar.mjs';

// Private query metadata. Keep persisted titles, instructions, lessons and task
// content in the held SQLite reader. The controller owns live runtime flags and
// locale-sensitive sidebar order for the duration of a request.
export function captureSnapshotOwners(state,active){
 const sidebar=ordinarySidebarState(state);
 const projects=sidebar.projects.map(({id,root})=>({id,root}));
 if(active&&!hasOrdinaryProjectOrder(state)){
  const index=projects.findIndex(project=>project.id===active.projectId);
  if(index>0)projects.unshift(...projects.splice(index,1));
 }
 const tasks=active?sidebar.tasks.filter(row=>row.projectId===active.projectId&&!row.archived):[];
 return {query:{active,projects,tasks:tasks.map(row=>row.id)},runtime:tasks.map(row=>({runtimeBusy:row.runtimeBusy,runtimeStatus:row.runtimeStatus}))};
}

export function nativeCodeSnapshot(rows,owners,selection,revision,capabilities){
 const {projects,tasks}=owners.query;
 if(!rows||!Array.isArray(rows.projects)||rows.projects.length!==projects.length||
    !Array.isArray(rows.tasks)||rows.tasks.length!==tasks.length||typeof rows.memories!=='string'||!Array.isArray(rows.workflows)||
    rows.projects.some((row,i)=>row.id!==projects[i].id)||rows.tasks.some((row,i)=>row.id!==tasks[i]||row.projectId!==selection.target?.projectId)){
  throw Object.assign(Error('Saved sidebar ownership changed.'),{code:'stale'});
 }
 return {revision,selection:selection.selection,active:selection.target,capabilities,memories:rows.memories,workflows:rows.workflows,
  projects:{items:rows.projects,nextCursor:null},tasks:{items:rows.tasks.map((row,i)=>({...row,...owners.runtime[i]})),nextCursor:null}};
}
